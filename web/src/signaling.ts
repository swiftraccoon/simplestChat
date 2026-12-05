import type { TelemetryHandler, TelemetryOutcome } from './telemetry-types';
import type { ClientMessage, RequestCommand, RequestResponses, ServerMessage } from './protocol';
import { decodeServerMessage } from './protocol-validation';

export type MessageHandler = (msg: ServerMessage) => void;
/** A reply matched to a request by the id the request carried. */
export type Reply<Type extends ServerMessage['type']> = Extract<ServerMessage, { type: Type }> & {
  requestId: string;
};
export interface ConnectionTicket {
  ticket: string;
  expiresIn: number;
}
type TicketProvider = (token: string, signal: AbortSignal) => Promise<ConnectionTicket>;
const TICKET_DEADLINE_MS = 15_000;

/** Missing acknowledgement does not prove that a command was rejected. */
export class SignalingRequestTimeoutError extends Error {
  constructor(responseType: RequestResponses[keyof RequestResponses]) {
    super(`Timeout waiting for ${responseType}`);
    this.name = 'SignalingRequestTimeoutError';
  }
}

const RECONNECT_DEADLINE_MS = 120_000;
const AUTHENTICATION_RENEWAL_TIMEOUT_MS = 5000;
const AUTHENTICATION_RENEWAL_DEADLINE_MS = 15_000;
const AUTHENTICATION_RENEWAL_MAX_ATTEMPTS = 3;
const AUTHENTICATION_RENEWAL_JITTER_MS = 250;

export class SignalingClient {
  private readonly ticketProvider: TicketProvider;

  private ws: WebSocket | null = null;
  private telemetry: TelemetryHandler | undefined;
  private connectingAt = 0;

  setTelemetryHandler(handler: TelemetryHandler): void {
    this.telemetry = (event) => {
      try {
        handler(event);
      } catch {
        /* Telemetry cannot interrupt authentication or signaling. */
      }
    };
  }
  private url: string;
  private onMessage: MessageHandler | null = null;
  private onStatusChange: ((status: 'connected' | 'disconnected' | 'connecting') => void) | null =
    null;
  private reconnectTimer: ReturnType<typeof setTimeout> | null = null;
  private shouldReconnect = true;
  private reconnectAttempt = 0;
  private reconnectDeadline: ReturnType<typeof setTimeout> | null = null;
  private restarting = false;
  private recoveryFailed = false;
  private onReconnectFailed: (() => void) | null = null;
  private onConnectionLost: (() => void) | null = null;
  private onReconnected: (() => void) | null = null;
  private reconnectGate: (() => boolean) | null = null;
  private reconnectDeferred = false;
  private wasConnected = false;
  private currentToken: string | undefined;
  private socketToken: string | undefined;
  private ticketRequest: {
    controller: AbortController;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;
  private renewalSequence = 0;
  private renewal: {
    requestId: string;
    token: string;
    deadline: number;
    timer: ReturnType<typeof setTimeout>;
  } | null = null;
  private renewalBudget: {
    socket: WebSocket;
    deadline: number;
    attempts: number;
    retryTimer: ReturnType<typeof setTimeout> | null;
  } | null = null;

  // Never reset the sequence on room changes or reconnects. Authentication and
  // social requests own separate ID namespaces and response handlers.
  private requestSequence = 0n;
  private pendingRequests = new Map<
    string,
    {
      responseType: RequestResponses[keyof RequestResponses];
      deadline: number;
      resolve: (msg: ServerMessage) => void;
      reject: (err: Error) => void;
    }
  >();

  constructor(url: string, ticketProvider: TicketProvider) {
    this.ticketProvider = ticketProvider;

    this.url = url;
  }

  setOnMessage(handler: MessageHandler): void {
    this.onMessage = handler;
  }

  setOnStatusChange(handler: (status: 'connected' | 'disconnected' | 'connecting') => void): void {
    this.onStatusChange = handler;
  }

  /** Called when WS reconnects after a disconnect (for session recovery) */
  setOnReconnected(handler: () => void): void {
    this.onReconnected = handler;
  }

  setOnReconnectFailed(handler: () => void): void {
    this.onReconnectFailed = handler;
  }

  setOnConnectionLost(handler: () => void): void {
    this.onConnectionLost = handler;
  }

  /** Explicit user retry keeps the current identity and starts a fresh budget. */
  retryConnection(): void {
    this.restarting = true;
    this.shouldReconnect = true;
    this.startReconnectDeadline();
    this.connect();
  }

  /** Room recovery, explicit leave, or a replacement membership ends restart intent. */
  completeRestartRecovery(): void {
    this.restarting = false;
    this.clearReconnectDeadline();
    // Leaving the room must not leave an unbounded background connection attempt.
    if (this.shouldReconnect && this.wasConnected && !this.connected) this.startReconnectDeadline();
  }

  /**
   * Decides whether a lost connection reconnects now. A closed gate defers the
   * reconnect until resumeDeferredReconnect(): outside a room in a hidden tab
   * the server's idle close would otherwise start a five-minute reconnect loop.
   */
  setReconnectGate(gate: () => boolean): void {
    this.reconnectGate = gate;
  }

  /** Reconnects a connection the gate deferred, for example once the page is visible again. */
  resumeDeferredReconnect(): void {
    if (!this.reconnectDeferred) return;
    this.reconnectDeferred = false;
    this.startReconnectDeadline();
    this.connect(this.currentToken);
  }

  connect(token?: string): void {
    if (this.ticketRequest) {
      if (token === undefined || token === this.currentToken) return;
      this.cancelTicketRequest();
    }
    if (this.ws?.readyState === WebSocket.OPEN || this.ws?.readyState === WebSocket.CONNECTING)
      return;

    this.reconnectDeferred = false;
    this.shouldReconnect = true;
    this.currentToken = token ?? this.currentToken;
    this.recoveryFailed = false;
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    this.connectingAt = performance.now();
    this.telemetry?.({ name: 'connection', outcome: 'started' });
    this.onStatusChange?.('connecting');

    const credential = this.currentToken;
    if (credential) {
      this.startReconnectDeadline();
      this.prepareSocket(credential).catch(() => {
        console.error('[ws] connection preparation failed');
      });
    } else this.openSocket(['simplestchat']);
  }

  /** Every authenticated connection receives a fresh, short-lived, single-use handshake ticket. */
  private async prepareSocket(token: string): Promise<void> {
    const controller = new AbortController();
    const request = { controller, timer: setTimeout(() => controller.abort(), TICKET_DEADLINE_MS) };
    this.ticketRequest = request;
    const started = performance.now();
    const wallStarted = Date.now();
    const owns = (): boolean =>
      this.ticketRequest === request && this.shouldReconnect && this.currentToken === token;
    let abort: () => void = () => {};
    try {
      const stopped = new Promise<never>((_, reject) => {
        abort = () => reject(new DOMException('Connection preparation cancelled', 'AbortError'));
        controller.signal.addEventListener('abort', abort, { once: true });
      });
      const work = Promise.resolve().then(() => {
        // A synchronous account replacement can retire this intent before HTTP starts.
        if (!owns() || controller.signal.aborted) throw new Error('Retired connection');
        return this.ticketProvider(token, controller.signal);
      });
      const ticket = await Promise.race([work, stopped]);
      if (!owns()) return;
      const lifetime = Math.min(TICKET_DEADLINE_MS, ticket.expiresIn * 1000);
      if (
        controller.signal.aborted ||
        performance.now() >= started + lifetime ||
        Date.now() >= wallStarted + lifetime
      )
        throw new Error('Connection preparation expired');
      this.openSocket(['simplestchat', `ticket.${ticket.ticket}`], token);
      this.ticketRequest = null;
    } catch {
      if (!owns()) return;
      this.ticketRequest = null;
      // Never log provider errors: an HTTP implementation could include credentials.
      console.error('[ws] connection authorization failed');
      this.telemetry?.({ name: 'connection', outcome: 'error' });
      this.onStatusChange?.('disconnected');
      this.rejectAllPending('Connection authorization failed');
      if (!this.shouldReconnect || this.currentToken !== token || this.ticketRequest || this.ws)
        return;
      if (this.reconnectGate && !this.reconnectGate()) this.reconnectDeferred = true;
      else this.scheduleReconnect();
    } finally {
      clearTimeout(request.timer);
      controller.signal.removeEventListener('abort', abort);
      controller.abort();
    }
  }

  private cancelTicketRequest(): void {
    const request = this.ticketRequest;
    this.ticketRequest = null;
    if (request) {
      clearTimeout(request.timer);
      request.controller.abort();
    }
  }

  private openSocket(protocols: string[], token?: string): void {
    const socket = new WebSocket(this.url, protocols);
    this.clearRenewal();
    this.socketToken = token;
    this.ws = socket;

    socket.onopen = () => {
      if (this.ws !== socket) return;
      this.telemetry?.({
        name: 'connection',
        outcome: 'ok',
        durationMs: performance.now() - this.connectingAt,
      });
      console.log('[ws] connected');
      const wasReconnect = this.wasConnected;
      this.wasConnected = true;
      this.reconnectAttempt = 0;
      if (!this.restarting) this.clearReconnectDeadline();
      // A refresh can finish while the old handshake is still CONNECTING.
      this.renewAuthentication();
      if (this.ws !== socket || socket.readyState !== WebSocket.OPEN) return;
      this.onStatusChange?.('connected');
      if (wasReconnect) {
        this.onReconnected?.();
      }
    };

    socket.onmessage = (event) => {
      if (this.ws !== socket) return;
      let msg: ServerMessage;
      try {
        const data: unknown = event.data;
        if (typeof data !== 'string') throw new Error('Expected a text message');
        const parsed: unknown = JSON.parse(data);
        msg = decodeServerMessage(parsed);
      } catch {
        // Do not resolve a request or expose untrusted payloads in diagnostics.
        console.error('[ws] ignored invalid server message');
        return;
      }

      try {
        // Renewal has its own correlation and never consumes an unrelated room
        // request's generic error or forwards credentials into room handlers.
        if (
          msg.type === 'authenticationRenewed' ||
          msg.type === 'authenticationRenewalFailed' ||
          msg.type === 'authenticationRenewalDeferred'
        ) {
          if (this.renewal?.requestId !== msg.requestId) return;
          if (performance.now() >= this.renewal.deadline) {
            this.failRenewal(socket);
            return;
          }
          if (msg.type === 'authenticationRenewalDeferred') {
            this.deferRenewal(socket, msg.retryAfterMs, msg.expiresAt);
            return;
          }
          const token = this.renewal.token;
          this.clearRenewal();
          if (msg.type === 'authenticationRenewalFailed') {
            this.failRenewal(socket);
          } else {
            this.socketToken = token;
            this.renewAuthentication();
          }
          return;
        }
        if (msg.type === 'serverRestarting') {
          this.restarting = true;
          this.startReconnectDeadline();
          this.rejectAllPending('Server restarting');
        }
        if (
          'requestId' in msg &&
          msg.requestId !== undefined &&
          msg.type !== 'socialResponse' &&
          msg.type !== 'socialError'
        ) {
          const pending = this.pendingRequests.get(msg.requestId);
          // Unknown, duplicate and late replies are never application events.
          if (!pending || (msg.type !== pending.responseType && msg.type !== 'error')) return;
          this.pendingRequests.delete(msg.requestId);
          if (performance.now() >= pending.deadline) {
            pending.reject(new SignalingRequestTimeoutError(pending.responseType));
          } else if (msg.type === 'error') {
            pending.reject(
              Object.assign(new Error(msg.message), { name: 'ServerError', code: msg.code }),
            );
          } else {
            pending.resolve(msg);
          }
          return;
        }

        // These are exclusively request replies. A missing correlation ID must
        // not satisfy a browser request or reach room/join handlers.
        if (
          msg.type === 'routerRtpCapabilities' ||
          msg.type === 'transportCreated' ||
          msg.type === 'transportConnected' ||
          msg.type === 'producerCreated' ||
          msg.type === 'consumerCreated' ||
          msg.type === 'iceRestarted' ||
          msg.type === 'roomControlApplied' ||
          msg.type === 'reconnectResult'
        )
          return;

        this.onMessage?.(msg);
      } catch (e) {
        console.error('[ws] message handler failed:', e);
      }
    };

    socket.onclose = (event) => {
      // Authentication can replace a socket before its queued close arrives.
      // Only the current connection owns status, requests, and reconnect timers.
      if (this.ws !== socket) return;
      let outcome: TelemetryOutcome;
      switch (event?.code) {
        case 1000:
          outcome = 'normal_close';
          break;
        case 1001:
          outcome = 'going_away';
          break;
        case 1006:
          outcome = 'abnormal_close';
          break;
        case 1008:
          outcome = 'policy_close';
          break;
        case 1011:
        case 1012:
        case 1013:
          outcome = 'server_close';
          break;
        default:
          outcome = 'other_close';
      }
      this.telemetry?.({ name: 'connection', outcome });
      this.telemetry?.({
        name: 'connection',
        outcome: event?.wasClean ? 'clean_close' : 'unclean_close',
      });
      this.clearRenewal();
      this.ws = null;
      this.socketToken = undefined;
      console.log('[ws] disconnected');
      this.onStatusChange?.('disconnected');
      this.rejectAllPending('WebSocket closed');
      this.onConnectionLost?.();
      if (this.shouldReconnect) {
        if (this.reconnectGate && !this.reconnectGate()) {
          this.reconnectDeferred = true;
          console.log('[ws] reconnect deferred until the page is visible');
          return;
        }
        this.startReconnectDeadline();
        this.scheduleReconnect();
      }
    };

    socket.onerror = (e) => {
      if (this.ws !== socket) return;
      console.error('[ws] error:', e);
    };
  }

  disconnect(): void {
    const preparing = this.ticketRequest !== null;
    this.cancelTicketRequest();
    this.shouldReconnect = false;
    this.reconnectDeferred = false;
    this.wasConnected = false;
    this.reconnectAttempt = 0;
    this.currentToken = undefined;
    this.socketToken = undefined;
    this.clearRenewal();
    this.restarting = false;
    this.recoveryFailed = false;
    this.clearReconnectDeadline();
    if (this.reconnectTimer) {
      clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
    }
    const socket = this.ws;
    this.ws = null;
    socket?.close();
    this.rejectAllPending('Disconnected');
    if (socket || preparing) this.onStatusChange?.('disconnected');
  }

  send(msg: ClientMessage): void {
    if (this.ws?.readyState !== WebSocket.OPEN) {
      console.error('[ws] not connected, cannot send:', msg.type);
      return;
    }
    this.ws.send(JSON.stringify(msg));
  }

  /** Correlate a command's reply by a fresh ID and its protocol response type. */
  request<Type extends keyof RequestResponses>(
    msg: { type: Type } & RequestCommand<Type>,
    responseType: NoInfer<RequestResponses[Type]>,
    timeoutMs = 5000,
  ): Promise<Reply<RequestResponses[Type]>> {
    const socket = this.ws;
    if (socket?.readyState !== WebSocket.OPEN)
      return Promise.reject(new Error('WebSocket is not connected'));
    if (!Number.isFinite(timeoutMs) || timeoutMs <= 0 || timeoutMs > 2_147_483_647)
      return Promise.reject(new Error('Invalid request timeout'));
    const requestId = `request-${++this.requestSequence}`;
    return new Promise((resolve, reject) => {
      const pending = {
        responseType,
        deadline: performance.now() + timeoutMs,
        resolve: (m: ServerMessage) => {
          clearTimeout(timer);
          // The validated message's discriminant and request id were matched before
          // dispatch. TypeScript cannot narrow a discriminated union to a generic literal.
          resolve(m as Reply<RequestResponses[Type]>);
        },
        reject: (err: Error) => {
          clearTimeout(timer);
          reject(err);
        },
      };
      const timer = setTimeout(() => {
        if (!this.pendingRequests.delete(requestId)) return;
        pending.reject(new SignalingRequestTimeoutError(responseType));
      }, timeoutMs);
      this.pendingRequests.set(requestId, pending);

      try {
        socket.send(JSON.stringify({ ...msg, requestId }));
      } catch (error) {
        this.pendingRequests.delete(requestId);
        pending.reject(error instanceof Error ? error : new Error('Unable to send request'));
      }
    });
  }

  get connected(): boolean {
    return this.ws?.readyState === WebSocket.OPEN;
  }

  get reconnectExhausted(): boolean {
    return this.recoveryFailed;
  }

  /** Renew an authenticated socket in place; disconnected refresh updates its next handshake. */
  setToken(token: string | undefined): void {
    if (this.ticketRequest) {
      if (token === this.currentToken) return;
      this.cancelTicketRequest();
      this.currentToken = token;
      if (token) this.connect(token);
      else this.onStatusChange?.('disconnected');
      return;
    }
    this.currentToken = token;
    if (!token) this.clearRenewal();
    else this.renewAuthentication();
  }

  private renewAuthentication(): void {
    const socket = this.ws;
    const token = this.currentToken;
    if (
      !socket ||
      socket.readyState !== WebSocket.OPEN ||
      !this.socketToken ||
      !token ||
      this.renewal ||
      (this.renewalBudget !== null && this.renewalBudget.retryTimer !== null)
    )
      return;
    if (token === this.socketToken) {
      this.clearRenewal();
      return;
    }
    const now = performance.now();
    let budget = this.renewalBudget;
    if (!budget || budget.socket !== socket) {
      this.clearRenewal();
      budget = {
        socket,
        deadline: now + AUTHENTICATION_RENEWAL_DEADLINE_MS,
        attempts: 0,
        retryTimer: null,
      };
      this.renewalBudget = budget;
    }
    if (budget.attempts >= AUTHENTICATION_RENEWAL_MAX_ATTEMPTS || now >= budget.deadline) {
      this.failRenewal(socket);
      return;
    }
    budget.attempts++;
    const requestId = `auth-${++this.renewalSequence}`;
    const deadline = Math.min(now + AUTHENTICATION_RENEWAL_TIMEOUT_MS, budget.deadline);
    const timer = setTimeout(() => {
      if (this.ws !== socket || this.renewal?.requestId !== requestId) return;
      this.failRenewal(socket);
    }, deadline - now);
    this.renewal = { requestId, token, deadline, timer };
    try {
      socket.send(
        JSON.stringify({ type: 'renewAuthentication', requestId, token } satisfies ClientMessage),
      );
    } catch {
      this.failRenewal(socket);
    }
  }

  /** Retry temporary server contention without replacing the authenticated connection. */
  private deferRenewal(socket: WebSocket, retryAfterMs: number, expiresAt: number): void {
    const budget = this.renewalBudget;
    if (this.ws !== socket || !this.socketToken || budget?.socket !== socket) return;
    this.clearRenewalRequest();
    const now = performance.now();
    // Convert the accepted credential's wall-clock expiry once per response;
    // later deferrals may shorten this monotonic deadline, never extend it.
    budget.deadline = Math.min(budget.deadline, now + Math.max(0, expiresAt * 1000 - Date.now()));
    if (budget.attempts >= AUTHENTICATION_RENEWAL_MAX_ATTEMPTS || now >= budget.deadline) {
      this.failRenewal(socket);
      return;
    }
    const delay = retryAfterMs + Math.floor(Math.random() * AUTHENTICATION_RENEWAL_JITTER_MS);
    budget.retryTimer = setTimeout(
      () => {
        if (this.ws !== socket || this.renewalBudget !== budget) return;
        budget.retryTimer = null;
        if (performance.now() >= budget.deadline) this.failRenewal(socket);
        else this.renewAuthentication();
      },
      Math.min(delay, budget.deadline - now),
    );
  }

  private clearRenewalRequest(): void {
    if (this.renewal) clearTimeout(this.renewal.timer);
    this.renewal = null;
  }

  private clearRenewal(): void {
    this.clearRenewalRequest();
    if (this.renewalBudget !== null && this.renewalBudget.retryTimer !== null)
      clearTimeout(this.renewalBudget.retryTimer);
    this.renewalBudget = null;
  }

  private failRenewal(socket: WebSocket): void {
    if (this.ws !== socket) return;
    this.clearRenewal();
    // A bounded failed renewal falls back to the existing recovery path using
    // the latest token. Do not log the token, frame, or server response.
    console.error('[ws] authentication renewal failed; reconnecting');
    socket.close();
  }

  private scheduleReconnect(): void {
    // Equal jitter spreads recovering clients without immediate reconnect loops.
    // The exponential ceiling is 2s, 4s, 8s, 16s, then 30s; every delay uses
    // half to all of that ceiling and one overall deadline bounds the outage.
    const ceiling = Math.min(2000 * Math.pow(2, this.reconnectAttempt), 30000);
    const delay = Math.floor(ceiling / 2 + (Math.random() * ceiling) / 2);
    this.reconnectAttempt++;
    console.log(`[ws] reconnecting in ${delay}ms (attempt ${this.reconnectAttempt})`);
    this.reconnectTimer = setTimeout(() => {
      this.reconnectTimer = null;
      console.log('[ws] attempting reconnect...');
      this.connect(this.currentToken);
    }, delay);
  }

  private clearReconnectDeadline(): void {
    if (this.reconnectDeadline) clearTimeout(this.reconnectDeadline);
    this.reconnectDeadline = null;
  }

  private startReconnectDeadline(): void {
    if (this.reconnectDeadline !== null) return;
    this.reconnectDeadline = setTimeout(() => {
      this.reconnectDeadline = null;
      this.shouldReconnect = false;
      this.cancelTicketRequest();
      this.restarting = false;
      this.recoveryFailed = true;
      if (this.reconnectTimer) clearTimeout(this.reconnectTimer);
      this.reconnectTimer = null;
      const socket = this.ws;
      this.ws = null;
      this.socketToken = undefined;
      this.clearRenewal();
      socket?.close();
      this.rejectAllPending('Reconnection timed out');
      this.onStatusChange?.('disconnected');
      this.onReconnectFailed?.();
    }, RECONNECT_DEADLINE_MS);
  }

  private rejectAllPending(reason: string): void {
    const pending = this.pendingRequests;
    this.pendingRequests = new Map();
    for (const p of pending.values()) {
      p.reject(new Error(reason));
    }
  }
}
