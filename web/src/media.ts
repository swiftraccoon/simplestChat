import type { TelemetryMediaSource } from './telemetry-types';
import type { CallHealthSource, CallHealthState } from './call-health';
import type * as mediasoupClient from 'mediasoup-client';
// The pinned package barrel also exports test fixtures; load only its shipped Device module.
import { Device } from '../node_modules/mediasoup-client/lib/Device.js';
import { isProducerSource, type ClientMessage, type RequestResponses } from './protocol';
import { SignalingRequestTimeoutError, type SignalingClient } from './signaling';
import {
  loadScreenPresentationMode,
  screenCaptureConstraints,
  screenContentHint,
  screenEncodingOptions,
  supportsVp9ScreenSvc,
  NORMAL_CAMERA_SPATIAL_LAYER,
  PRESENTING_CAMERA_SPATIAL_LAYER,
  PRESENTATION_AUDIO_BITRATE,
} from './screen-presentation';

type MediaControl = Extract<
  ClientMessage,
  {
    type:
      | 'pauseProducer'
      | 'resumeProducer'
      | 'closeProducer'
      | 'pauseConsumer'
      | 'resumeConsumer'
      | 'closeConsumer'
      | 'setConsumerPreferredLayers'
      | 'restartIce';
  }
> & { requestId?: never };

const CONTROL_RESPONSES: { [K in MediaControl['type']]: RequestResponses[K] } = {
  pauseProducer: 'producerPaused',
  resumeProducer: 'producerResumed',
  closeProducer: 'mediaControlApplied',
  pauseConsumer: 'consumerPaused',
  resumeConsumer: 'consumerResumed',
  closeConsumer: 'mediaControlApplied',
  setConsumerPreferredLayers: 'mediaControlApplied',
  restartIce: 'iceRestarted',
};

import {
  captureConstraints,
  captureMedia,
  loadCapturePreferences,
  saveCapturePreferences,
  normalizeCapturePreferences,
  type CapturePreferences,
  type RemoteVideoQuality,
  type ScreenShareAudio,
  type ScreenShareResult,
} from './capture-preferences';
export * from './capture-preferences';

/** A live camera that has encoded no frame for this long has stalled. */
const CAMERA_STALL_MS = 10_000;
const CAMERA_CHECK_MS = 5_000;

/** Frames the sender encoded across its simulcast layers, or null when unknown. */
async function encodedFrames(producer: mediasoupClient.types.Producer): Promise<number | null> {
  try {
    let frames: number | null = null;
    (await producer.getStats()).forEach((stats: { type?: string; framesEncoded?: unknown }) => {
      if (stats.type === 'outbound-rtp' && typeof stats.framesEncoded === 'number')
        frames = (frames ?? 0) + stats.framesEncoded;
    });
    return frames;
  } catch {
    return null;
  }
}

export class MediaManager {
  private signaling: SignalingClient;
  private lifecycle = 0;
  private closed = false;
  private signalingSuspended = false;
  // Only controls for existing native resources are retained, never creation or
  // capture requests. Coalesce each resource's state while its socket recovers.
  private pendingControls = new Map<string, MediaControl>();
  private inFlightControls = new Map<string, { timedOut: boolean }>();
  private device: mediasoupClient.Device | null = null;
  private sendTransport: mediasoupClient.types.Transport | null = null;
  private recvTransport: mediasoupClient.types.Transport | null = null;
  private receiveVersion = 0;
  private receiveAbort = new AbortController();
  private receiveReplacement: Promise<void> | null = null;
  private receiveReplacementFrom: string | null = null;
  private readonly statsPending = new WeakMap<object, Promise<RTCStatsReport>>();
  private audioProducer: mediasoupClient.types.Producer | null = null;
  private audioVersion = 0;
  private audioRequested = false;
  private audioActivation: Promise<void> = Promise.resolve();
  private pendingAudioTrack: MediaStreamTrack | null = null;
  private capturePreferences = loadCapturePreferences();
  private videoProducer: mediasoupClient.types.Producer | null = null;
  private videoVersion = 0;
  private videoStarting = false;
  private pendingVideoTrack: MediaStreamTrack | null = null;
  private screenProducer: mediasoupClient.types.Producer | null = null;
  private screenAudioProducer: mediasoupClient.types.Producer | null = null;
  private screenVersion = 0;
  private screenStarting = false;
  private screenBudgetActive = false;
  private cameraPresentationPolicy: Promise<void> = Promise.resolve();
  private pendingScreenStream: MediaStream | null = null;
  private consumers = new Map<string, mediasoupClient.types.Consumer>();
  // Map producerId → consumerId for cleanup when producer closes
  private producerToConsumer = new Map<string, string>();
  // A lost close reply must not lose the server resource identity. Never evict
  // an unconfirmed retirement to make room for another subscription.
  private consumerRetirements = new Map<string, { id: string; task?: Promise<void> }>();
  /** Viewer-chosen quality per consumer; 'auto' leaves only the size cap. */
  private consumerQualities = new Map<string, RemoteVideoQuality>();
  /** Highest spatial layer the rendered tile can use, per consumer, or null. */
  private consumerSizeCaps = new Map<string, number | null>();
  private localStream: MediaStream | null = null;
  // ICE restart timers per transport
  private iceRestartTimers = new Map<string, ReturnType<typeof setTimeout>>();
  // Callback when screen share stops (browser "Stop sharing" or explicit stop)
  private onScreenShareStoppedCb: (() => void) | null = null;
  private screenAudioState: ScreenShareAudio = 'off';
  private onScreenShareAudioChangedCb: ((state: ScreenShareAudio) => void) | null = null;
  private unwatchScreenAudio: (() => void) | null = null;
  private onLocalCaptureStoppedCb: ((kind: 'audio' | 'video') => void) | null = null;
  private onControlErrorCb: (() => void) | null = null;
  private onTransportRebuildRequiredCb: ((direction: 'send' | 'recv') => void) | null = null;
  private onLocalVideoStalledCb: ((stalled: boolean) => void) | null = null;
  /** The camera producer's encoded frames when they last advanced, and when. */
  private cameraFlow: {
    producer: mediasoupClient.types.Producer;
    frames: number;
    progressAt: number;
    reopened: boolean;
  } | null = null;
  private cameraStalled = false;
  private cameraChecking = false;
  private pageActive = typeof document === 'undefined' || document.visibilityState !== 'hidden';
  private pageVersion = 0;
  private automaticVideoCapture = false;
  private lastResumeCheck = -Infinity;
  private readonly cameraTimer: ReturnType<typeof setInterval>;

  constructor(signaling: SignalingClient) {
    this.signaling = signaling;
    this.cameraTimer = setInterval(() => {
      this.checkCameraFlow().catch(() => {
        /* A failed check leaves the next one to decide. */
      });
    }, CAMERA_CHECK_MS);
  }

  /** The camera is live but sends nothing (true), or sends again (false). */
  set onLocalVideoStalled(callback: ((stalled: boolean) => void) | null) {
    this.onLocalVideoStalledCb = callback;
  }

  /**
   * An OS can stop delivering camera frames without ending the track, and the
   * producer then looks live while sending nothing. After CAMERA_STALL_MS
   * without an encoded frame the same camera is reopened once; if that brings
   * nothing back the user is told, and the broadcast stays on so it resumes
   * with the frames.
   */
  async checkCameraFlow(now = Date.now()): Promise<void> {
    if (this.cameraChecking) return;
    this.cameraChecking = true;
    try {
      const producer = this.videoProducer;
      const pageVersion = this.pageVersion;
      if (
        !producer ||
        producer.closed ||
        producer.paused ||
        this.closed ||
        !this.pageActive ||
        this.signalingSuspended
      ) {
        this.cameraFlow = null;
        this.setCameraStalled(false);
        return;
      }
      const frames = await encodedFrames(producer);
      const flow = this.cameraFlow;
      if (
        frames === null ||
        producer !== this.videoProducer ||
        !this.pageActive ||
        pageVersion !== this.pageVersion ||
        this.signalingSuspended
      )
        return;
      if (!flow || flow.producer !== producer || frames > flow.frames) {
        this.cameraFlow = { producer, frames, progressAt: now, reopened: false };
        this.setCameraStalled(false);
      } else if (now - flow.progressAt >= CAMERA_STALL_MS) {
        if (flow.reopened) {
          this.setCameraStalled(true);
        } else {
          flow.reopened = true;
          flow.progressAt = now;
          console.warn('[media] the camera stopped delivering frames; reopening it');
          this.automaticVideoCapture = true;
          try {
            await this.recaptureVideo(
              undefined,
              () => this.pageActive && pageVersion === this.pageVersion && !this.signalingSuspended,
            ).catch(() => false);
          } finally {
            this.automaticVideoCapture = false;
          }
        }
      }
    } finally {
      this.cameraChecking = false;
    }
  }

  /** Keep existing user choices; a background page cannot reopen a silent camera. */
  setPageActive(active: boolean): void {
    if (this.pageActive === active) return;
    this.pageActive = active;
    this.pageVersion++;
    this.cameraFlow = null;
    if (!active && this.automaticVideoCapture) this.pendingVideoTrack?.stop();
  }

  /** Lifecycle hints repair only unhealthy existing transports, never create capture. */
  resumeConnection(now = Date.now()): void {
    if (
      this.closed ||
      !this.pageActive ||
      this.signalingSuspended ||
      !this.signaling.connected ||
      now - this.lastResumeCheck < 3000
    )
      return;
    this.lastResumeCheck = now;
    for (const transport of [this.sendTransport, this.recvTransport]) {
      if (
        !transport ||
        transport.closed ||
        !['failed', 'disconnected'].includes(transport.connectionState)
      )
        continue;
      const timer = this.iceRestartTimers.get(transport.id);
      if (timer) clearTimeout(timer);
      this.iceRestartTimers.delete(transport.id);
      if (!this.pendingControls.has(`ice:${transport.id}`))
        this.sendControl({ type: 'restartIce', transportId: transport.id });
    }
  }

  private setCameraStalled(stalled: boolean): void {
    if (this.cameraStalled === stalled) return;
    this.cameraStalled = stalled;
    this.onLocalVideoStalledCb?.(stalled);
  }

  /** Keep media running, but wait for room ownership on the replacement socket. */
  suspendSignaling(): void {
    this.signalingSuspended = true;
    // Every unacknowledged command remains pending. Old promise completions
    // must not erase the replacement socket's attempt for the same resource.
    this.inFlightControls.clear();
  }

  /** Called only after the same room session resumes and reconciles its snapshot. */
  resumeSignaling(): void {
    if (this.closed || !this.signaling.connected) return;
    this.signalingSuspended = false;
    for (const key of this.pendingControls.keys()) this.flushControl(key);
  }

  private sendControl(message: MediaControl): void {
    if (this.closed) {
      // A native publication can finish after local teardown. Retire its late
      // server resource without retaining work for a future room session.
      if (message.type === 'closeProducer' || message.type === 'closeConsumer')
        this.signaling.send(message);
      return;
    }
    let key: string;
    if ('producerId' in message) key = `producer:${message.producerId}`;
    else if ('consumerId' in message) {
      key = `${message.type === 'setConsumerPreferredLayers' ? 'layers' : 'consumer'}:${message.consumerId}`;
      if (message.type === 'closeConsumer')
        this.pendingControls.delete(`layers:${message.consumerId}`);
    } else key = `ice:${message.transportId}`;
    if (this.inFlightControls.get(key)?.timedOut) this.inFlightControls.delete(key);
    this.pendingControls.set(key, message);
    this.flushControl(key);
  }

  private flushControl(key: string): void {
    if (this.signalingSuspended || !this.signaling.connected || this.inFlightControls.has(key))
      return;
    const message = this.pendingControls.get(key);
    if (!message) return;
    const attempt = { timedOut: false };
    this.inFlightControls.set(key, attempt);
    const isCurrent = () => !this.closed && this.inFlightControls.get(key) === attempt;
    this.requestControl(message, isCurrent)
      .then(() => {
        if (!isCurrent()) return;
        this.inFlightControls.delete(key);
        if (this.pendingControls.get(key) === message) this.pendingControls.delete(key);
        this.flushControl(key);
      })
      .catch((error: unknown) => {
        if (!isCurrent()) return;
        if (this.signalingSuspended || !this.signaling.connected) {
          this.inFlightControls.delete(key);
          return;
        }
        if (this.pendingControls.get(key) === message) {
          if (error instanceof SignalingRequestTimeoutError) {
            // An apparently open socket may already be unable to deliver.
            // Retain the desired state, but wait for recovery or another user
            // action instead of retrying every time an unrelated ACK arrives.
            attempt.timedOut = true;
          } else {
            this.inFlightControls.delete(key);
            this.pendingControls.delete(key);
            if (message.type === 'restartIce') {
              // The server no longer has this transport (its media worker died,
              // for one), so only fresh transports can restore media.
              const transportId = message.transportId;
              if (
                transportId === this.sendTransport?.id ||
                transportId === this.recvTransport?.id
              ) {
                console.warn(`[media] ICE restart failed for transport ${transportId}`);
                this.onTransportRebuildRequiredCb?.(
                  transportId === this.recvTransport?.id ? 'recv' : 'send',
                );
              }
              return;
            }
          }
          console.warn(`[media] ${message.type} could not be confirmed`);
          this.onControlErrorCb?.();
        } else {
          this.inFlightControls.delete(key);
        }
        this.flushControl(key);
      });
  }

  private async requestControl(message: MediaControl, isCurrent: () => boolean): Promise<void> {
    const response = await this.signaling.request(message, CONTROL_RESPONSES[message.type]);
    if (isCurrent() && response.type === 'iceRestarted')
      await this.handleIceRestarted(
        response.transportId,
        response.iceParameters,
        response.iceServers,
      );
  }

  /** Report rejected or timed-out controls without exposing server/native error details. */
  set onControlError(callback: (() => void) | null) {
    this.onControlErrorCb = callback;
  }

  /** Failed native recovery needs fresh transports; the room owns rebuilding and capture consent. */
  set onTransportRebuildRequired(callback: ((direction: 'send' | 'recv') => void) | null) {
    this.onTransportRebuildRequiredCb = callback;
  }

  /** Register callback for when screen share stops */
  set onScreenShareStopped(cb: (() => void) | null) {
    this.onScreenShareStoppedCb = cb;
  }

  set onScreenShareAudioChanged(cb: ((state: ScreenShareAudio) => void) | null) {
    this.onScreenShareAudioChangedCb = cb;
  }

  get screenShareAudio(): ScreenShareAudio {
    return this.screenAudioState;
  }

  private setScreenAudio(state: ScreenShareAudio): void {
    this.screenAudioState = state;
    try {
      this.onScreenShareAudioChangedCb?.(state);
    } catch {
      /* A stale view must not interrupt capture cleanup. */
    }
  }

  /** Report external capture termination without automatically reopening a device. */
  set onLocalCaptureStopped(cb: ((kind: 'audio' | 'video') => void) | null) {
    this.onLocalCaptureStoppedCb = cb;
  }

  get audioEnabled(): boolean {
    return (
      this.audioProducer?.closed === false &&
      !this.audioProducer.paused &&
      this.audioProducer.track?.readyState === 'live'
    );
  }

  get videoEnabled(): boolean {
    return (
      this.videoProducer?.closed === false &&
      !this.videoProducer.paused &&
      this.videoProducer.track?.readyState === 'live'
    );
  }

  private localCaptureStopped(kind: 'audio' | 'video'): void {
    if (this.closed) return;
    const producer = kind === 'audio' ? this.audioProducer : this.videoProducer;
    if (producer) {
      this.closeLocalProducer(producer.id);
      this.sendControl({ type: 'closeProducer', producerId: producer.id });
    } else if (kind === 'audio') {
      this.cancelAudioActivation();
      this.stopLocalAudioTrack();
    } else {
      this.videoVersion++;
      this.videoStarting = false;
      this.pendingVideoTrack?.stop();
      this.stopLocalVideoTrack();
    }
    this.onLocalCaptureStoppedCb?.(kind);
  }

  /** A track can end before produce/replaceTrack has finished adopting it. */
  private watchPendingCapture(
    track: MediaStreamTrack,
    kind: 'audio' | 'video',
    isCurrent: () => boolean,
  ): () => void {
    const onEnded = () => {
      if (isCurrent()) this.localCaptureStopped(kind);
    };
    track.addEventListener('ended', onEnded);
    if (track.readyState === 'ended') onEnded();
    return () => track.removeEventListener('ended', onEnded);
  }

  private watchLocalProducer(
    producer: mediasoupClient.types.Producer,
    kind: 'audio' | 'video',
  ): void {
    // mediasoup follows the current track across replacements. Ignore retired
    // producers and intentionally paused capture; track.stop() itself is silent.
    producer.on('trackended', () => {
      const current = kind === 'audio' ? this.audioProducer : this.videoProducer;
      if (current === producer && !producer.paused) this.localCaptureStopped(kind);
    });
  }

  /** Configure future capture without starting a camera or microphone. */
  setCapturePreferences(preferences: CapturePreferences): void {
    this.capturePreferences = normalizeCapturePreferences(preferences);
    saveCapturePreferences(this.capturePreferences);
  }

  /** Load device, create transports */
  async setup(): Promise<void> {
    const generation = this.lifecycle;
    const assertCurrent = () => {
      if (this.closed || generation !== this.lifecycle) throw new Error('Media session closed');
    };
    assertCurrent();
    // 1. Get router RTP capabilities
    const capsResponse = await this.signaling.request(
      { type: 'getRouterRtpCapabilities' },
      'routerRtpCapabilities',
    );
    assertCurrent();

    // 2. Load device
    const device = await Device.factory();
    assertCurrent();
    this.device = device;
    await device.load({ routerRtpCapabilities: capsResponse.rtpCapabilities });
    assertCurrent();
    console.log('[media] device loaded');

    // 3. Create send transport
    const sendResponse = await this.signaling.request(
      { type: 'createSendTransport' },
      'transportCreated',
    );
    assertCurrent();

    const sendTransport = device.createSendTransport({
      id: sendResponse.transportId,
      iceParameters: sendResponse.iceParameters,
      iceCandidates: sendResponse.iceCandidates,
      dtlsParameters: sendResponse.dtlsParameters,
      ...(sendResponse.iceServers !== undefined && { iceServers: sendResponse.iceServers }),
    });
    this.sendTransport = sendTransport;

    sendTransport.on('connect', ({ dtlsParameters }, callback, errback) => {
      try {
        assertCurrent();
      } catch (error) {
        errback(error instanceof Error ? error : new Error('Media session closed'));
        return;
      }
      this.signaling
        .request(
          { type: 'connectTransport', transportId: sendTransport.id, dtlsParameters },
          'transportConnected',
        )
        .then(() => {
          assertCurrent();
          callback();
        })
        .catch(errback);
    });

    sendTransport.on('produce', ({ kind, rtpParameters, appData }, callback, errback) => {
      const produce = async () => {
        assertCurrent();
        const source: unknown = appData['source'];
        if (!isProducerSource(kind, source)) throw new Error('Invalid media producer source');
        const resp = await this.signaling.request(
          {
            type: 'produce',
            transportId: sendTransport.id,
            kind,
            rtpParameters,
            source,
          },
          'producerCreated',
        );
        assertCurrent();
        callback({ id: resp.producerId });
      };
      produce().catch((error) =>
        errback(error instanceof Error ? error : new Error('Unable to publish media')),
      );
    });

    this.setupIceRecovery(this.sendTransport);

    console.log('[media] send transport created:', this.sendTransport.id);

    // 4. Create recv transport
    const recvResponse = await this.signaling.request(
      { type: 'createRecvTransport' },
      'transportCreated',
    );
    assertCurrent();

    this.adoptReceiveTransport(recvResponse, generation);
  }

  private adoptReceiveTransport(
    recvResponse: Extract<import('./protocol').ServerMessage, { type: 'transportCreated' }>,
    generation: number,
  ): void {
    const device = this.device;
    const receiveVersion = this.receiveVersion;
    if (!device || this.closed || generation !== this.lifecycle)
      throw new Error('Media session closed');
    const recvTransport = device.createRecvTransport({
      id: recvResponse.transportId,
      iceParameters: recvResponse.iceParameters,
      iceCandidates: recvResponse.iceCandidates,
      dtlsParameters: recvResponse.dtlsParameters,
      ...(recvResponse.iceServers !== undefined && { iceServers: recvResponse.iceServers }),
    });
    this.recvTransport = recvTransport;
    const assertCurrent = () => {
      if (
        this.closed ||
        generation !== this.lifecycle ||
        receiveVersion !== this.receiveVersion ||
        this.recvTransport !== recvTransport
      )
        throw new Error('Incoming media changed');
    };

    recvTransport.on('connect', ({ dtlsParameters }, callback, errback) => {
      try {
        assertCurrent();
      } catch (error) {
        errback(error instanceof Error ? error : new Error('Media session closed'));
        return;
      }
      this.signaling
        .request(
          { type: 'connectTransport', transportId: recvTransport.id, dtlsParameters },
          'transportConnected',
        )
        .then(() => {
          assertCurrent();
          callback();
        })
        .catch(errback);
    });

    this.setupIceRecovery(this.recvTransport);

    console.log('[media] recv transport created:', this.recvTransport.id);
  }

  /** The server owns an idempotent old-to-new swap. Retain the old identity after
   * an uncertain reply so an explicit retry cannot replace a newer receiver. */
  replaceReceiveTransport(): Promise<void> {
    if (this.receiveReplacement) return this.receiveReplacement;
    const generation = this.lifecycle;
    const old = this.recvTransport;
    const expected = this.receiveReplacementFrom ?? old?.id;
    if (
      this.closed ||
      !this.device ||
      !expected ||
      this.signalingSuspended ||
      !this.signaling.connected
    )
      return Promise.reject(new Error('Incoming media connection is not ready'));
    this.receiveReplacementFrom = expected;
    const version = ++this.receiveVersion;
    this.clearReceiveTransport();
    const task = this.signaling
      .request({ type: 'replaceRecvTransport', transportId: expected }, 'transportCreated')
      .then((response) => {
        if (this.closed || generation !== this.lifecycle || version !== this.receiveVersion)
          throw new Error('Incoming media changed');
        this.adoptReceiveTransport(response, generation);
        this.receiveReplacementFrom = null;
      })
      .finally(() => {
        if (this.receiveReplacement === task) this.receiveReplacement = null;
      });
    this.receiveReplacement = task;
    return task;
  }

  private clearReceiveTransport(): void {
    this.receiveAbort.abort();
    this.receiveAbort = new AbortController();
    const transport = this.recvTransport;
    this.recvTransport = null;
    if (transport) {
      clearTimeout(this.iceRestartTimers.get(transport.id));
      this.iceRestartTimers.delete(transport.id);
      this.pendingControls.delete(`ice:${transport.id}`);
      this.inFlightControls.delete(`ice:${transport.id}`);
    }
    for (const id of Array.from(this.producerToConsumer.keys()))
      this.closeConsumerByProducer(id, false);
    for (const retirement of this.consumerRetirements.values()) {
      this.pendingControls.delete(`consumer:${retirement.id}`);
      this.inFlightControls.delete(`consumer:${retirement.id}`);
    }
    this.consumerRetirements.clear();
    transport?.close();
  }

  /** Monitor transport connection state and request ICE restart on failure */
  private setupIceRecovery(transport: mediasoupClient.types.Transport): void {
    transport.on('connectionstatechange', (state) => {
      if (this.closed || (this.sendTransport !== transport && this.recvTransport !== transport))
        return;
      console.log(`[media] transport ${transport.id} connection state: ${state}`);

      if (state === 'disconnected') {
        // Wait 3 seconds before requesting ICE restart
        if (!this.iceRestartTimers.has(transport.id)) {
          const timer = setTimeout(() => {
            this.iceRestartTimers.delete(transport.id);
            if (
              this.closed ||
              (this.sendTransport !== transport && this.recvTransport !== transport)
            )
              return;
            console.log(`[media] requesting ICE restart for transport ${transport.id}`);
            this.sendControl({ type: 'restartIce', transportId: transport.id });
          }, 3000);
          this.iceRestartTimers.set(transport.id, timer);
        }
      } else if (state === 'failed') {
        // Clear any pending timer and restart immediately
        const timer = this.iceRestartTimers.get(transport.id);
        if (timer) {
          clearTimeout(timer);
          this.iceRestartTimers.delete(transport.id);
        }
        console.log(`[media] requesting immediate ICE restart for transport ${transport.id}`);
        this.sendControl({ type: 'restartIce', transportId: transport.id });
      } else if (state === 'connected') {
        this.pendingControls.delete(`ice:${transport.id}`);
        // Clear pending restart timer if connection recovered on its own
        const timer = this.iceRestartTimers.get(transport.id);
        if (timer) {
          clearTimeout(timer);
          this.iceRestartTimers.delete(transport.id);
        }
      }
    });
  }

  /**
   * Apply refreshed credentials to the current transport, not a retired room.
   * This handles the library's asynchronous rejection; a fulfilled operation
   * only means credentials were applied, not that connectivity has recovered.
   */
  private async handleIceRestarted(
    transportId: string,
    iceParameters: mediasoupClient.types.IceParameters,
    iceServers?: RTCIceServer[],
  ): Promise<void> {
    const transport =
      this.sendTransport?.id === transportId
        ? this.sendTransport
        : this.recvTransport?.id === transportId
          ? this.recvTransport
          : null;

    const generation = this.lifecycle;
    const isCurrent = () =>
      !this.closed &&
      generation === this.lifecycle &&
      !transport?.closed &&
      (transport === this.sendTransport || transport === this.recvTransport);
    if (!transport || !isCurrent()) return;
    try {
      // TURN credentials expire after the server's TURN_TTL; the ones minted at
      // transport creation cannot gather relay candidates on a long call.
      // The server emits an empty list when TURN is disabled. Firefox rejects
      // even that no-op update, despite supporting ICE restart itself.
      if (iceServers?.length) await transport.updateIceServers({ iceServers });
      if (!isCurrent()) return;
      await transport.restartIce({ iceParameters });
    } catch (error) {
      // Avoid logging credentials or browser-native error details. Retired
      // operations have no effect on the replacement room's diagnostics.
      if (!isCurrent()) return;
      if (!(error instanceof Error && error.name === 'UnsupportedError'))
        console.warn(`[media] ICE restart failed for transport ${transportId}`);
      // A rejected restart may leave native ICE permanently failed, with no
      // further state event to retry. The same safe rebuild used by Firefox's
      // unsupported TURN updates retires those transports and stops capture.
      this.onTransportRebuildRequiredCb?.(transport === this.recvTransport ? 'recv' : 'send');
      return;
    }
    if (isCurrent())
      console.log(`[media] ICE restart credentials applied for transport ${transportId}`);
  }

  /** Serialize capture and discard results after mute, leave, or producer revocation. */
  private async activateAudio(version: number): Promise<void> {
    const transport = this.sendTransport;
    const isCurrent = () => version === this.audioVersion && transport === this.sendTransport;
    if (!transport || !isCurrent() || this.audioEnabled) return;

    let track: MediaStreamTrack | undefined;
    let unwatchCapture: (() => void) | undefined;
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: captureConstraints(this.capturePreferences, 'audio'),
      });
      track = stream.getAudioTracks()[0];
      if (!track) throw new Error('No microphone track was available');
      // A produce/replaceTrack operation can outlive a PTT release. Keep its
      // track silent until the operation completes and the intent is rechecked.
      track.enabled = false;
      if (!isCurrent()) return;
      this.pendingAudioTrack = track;
      unwatchCapture = this.watchPendingCapture(track, 'audio', isCurrent);
      if (!isCurrent()) return;

      const existing = this.audioProducer;
      if (existing) {
        await existing.replaceTrack({ track });
        if (!isCurrent() || this.audioProducer !== existing) return;
        if (track.readyState === 'ended') {
          this.localCaptureStopped('audio');
          return;
        }
        existing.resume();
        this.sendControl({ type: 'resumeProducer', producerId: existing.id });
      } else {
        // DTX lets a silent microphone send a few packets a second instead of
        // fifty; in-band FEC stays on. Both are negotiated in this producer's
        // SDP by mediasoup-client.
        const producer = await transport.produce({
          track,
          appData: { source: 'microphone' },
          codecOptions: {
            opusDtx: true,
            opusFec: true,
            opusMaxAverageBitrate: PRESENTATION_AUDIO_BITRATE,
          },
        });
        if (!isCurrent() || track.readyState === 'ended') {
          producer.close();
          this.sendControl({ type: 'closeProducer', producerId: producer.id });
          if (isCurrent()) this.localCaptureStopped('audio');
          return;
        }
        producer.resume();
        this.audioProducer = producer;
        this.watchLocalProducer(producer, 'audio');
      }

      this.stopLocalAudioTrack();
      if (!this.localStream) this.localStream = new MediaStream();
      this.localStream.addTrack(track);
      track.enabled = true;
      track = undefined; // Ownership transferred to the producer/local stream.
    } catch (error) {
      // Replacing a track now rejects if its producer closes while awaiting it.
      // A cancelled capture owns cleanup, but cannot fail a newer user intent.
      if (!isCurrent()) return;
      this.audioRequested = false;
      throw error;
    } finally {
      unwatchCapture?.();
      track?.stop();
      this.pendingAudioTrack = null;
    }
  }

  /** Lazily capture camera and create video producer with simulcast */
  private async ensureVideoProducer(): Promise<boolean> {
    if (this.videoProducer) return true;
    const transport = this.sendTransport;
    if (!transport || this.videoStarting) return false;
    const version = ++this.videoVersion;
    this.videoStarting = true;
    const isCurrent = () => version === this.videoVersion && transport === this.sendTransport;
    let videoTrack: MediaStreamTrack | undefined;
    let unwatchCapture: (() => void) | undefined;
    try {
      const stream = await captureMedia(
        { video: captureConstraints(this.capturePreferences, 'video') },
        isCurrent,
      );
      videoTrack = stream.getVideoTracks()[0];
      if (!videoTrack || !isCurrent()) return false;
      this.pendingVideoTrack = videoTrack;
      unwatchCapture = this.watchPendingCapture(videoTrack, 'video', isCurrent);
      if (!isCurrent()) return false;
      const producer = await transport.produce({
        track: videoTrack,
        encodings: [
          { rid: 'r0', maxBitrate: 100_000, scaleResolutionDownBy: 4 },
          { rid: 'r1', maxBitrate: 300_000, scaleResolutionDownBy: 2 },
          {
            rid: 'r2',
            maxBitrate: this.capturePreferences.resolution === '1080p' ? 2_500_000 : 900_000,
          },
        ],
        codecOptions: { videoGoogleStartBitrate: 1000 },
        appData: { source: 'camera' },
      });
      if (!isCurrent() || videoTrack.readyState === 'ended') {
        producer.close();
        this.sendControl({ type: 'closeProducer', producerId: producer.id });
        if (isCurrent()) this.localCaptureStopped('video');
        return false;
      }
      this.videoProducer = producer;
      this.watchLocalProducer(producer, 'video');
      try {
        if (this.screenBudgetActive) await this.syncCameraPresentationBudget();
      } catch (error) {
        if (this.videoProducer === producer) this.videoProducer = null;
        producer.close();
        this.sendControl({ type: 'closeProducer', producerId: producer.id });
        throw error;
      }
      if (!isCurrent() || producer.closed || producer.track?.readyState === 'ended') {
        if (this.videoProducer === producer) this.videoProducer = null;
        producer.close();
        this.sendControl({ type: 'closeProducer', producerId: producer.id });
        return false;
      }
      if (!this.localStream) this.localStream = new MediaStream();
      this.localStream.addTrack(videoTrack);
      videoTrack = undefined;
      return true;
    } finally {
      unwatchCapture?.();
      if (this.pendingVideoTrack === videoTrack) this.pendingVideoTrack = null;
      videoTrack?.stop();
      if (isCurrent()) {
        this.videoStarting = false;
        this.pendingVideoTrack = null;
      }
    }
  }

  /** Consume a remote producer, returns the track */
  async consume(producerId: string): Promise<MediaStreamTrack> {
    const device = this.device;
    const transport = this.recvTransport;
    const generation = this.lifecycle;
    const receiveVersion = this.receiveVersion;
    if (this.closed || !device || !transport) {
      throw new Error('Device/transport not ready');
    }
    const isCurrent = () =>
      !this.closed &&
      generation === this.lifecycle &&
      receiveVersion === this.receiveVersion &&
      this.device === device &&
      this.recvTransport === transport;
    const assertCurrent = () => {
      if (!isCurrent()) throw new Error('Media session closed');
    };

    if (this.consumerRetirements.has(producerId)) {
      await this.retireConsumerByProducer(producerId);
      assertCurrent();
    }

    const response = await this.signaling.request(
      { type: 'consume', producerId, rtpCapabilities: device.recvRtpCapabilities },
      'consumerCreated',
    );
    assertCurrent();

    let consumer: mediasoupClient.types.Consumer | undefined;
    try {
      const pending = transport.consume({
        id: response.consumerId,
        producerId: response.producerId,
        kind: response.kind,
        rtpParameters: response.rtpParameters,
      });
      let accepting = true;
      let timedOut = false;
      // A timed-out native negotiation can still finish. It owns only its old
      // consumer, never the replacement's producer-to-consumer mapping.
      pending
        .then(
          (late) => {
            if (!accepting || !isCurrent()) late.close();
          },
          () => {},
        )
        .catch(() => {});
      let timer: ReturnType<typeof setTimeout> | undefined;
      const signal = this.receiveAbort.signal;
      let aborted: (() => void) | undefined;
      try {
        consumer = await Promise.race([
          pending,
          new Promise<never>((_, reject) => {
            timer = setTimeout(() => {
              accepting = false;
              timedOut = true;
              reject(new Error('Incoming media setup timed out'));
            }, 10_000);
          }),
          new Promise<never>((_, reject) => {
            aborted = () =>
              reject(new Error(this.closed ? 'Media session closed' : 'Incoming media changed'));
            if (signal.aborted) aborted();
            else signal.addEventListener('abort', aborted, { once: true });
          }),
        ]);
      } catch (error) {
        accepting = false;
        if (timedOut && isCurrent()) {
          this.receiveReplacementFrom ??= transport.id;
          this.receiveVersion++;
          this.clearReceiveTransport();
          this.onTransportRebuildRequiredCb?.('recv');
        }
        throw error;
      } finally {
        clearTimeout(timer);
        if (aborted) signal.removeEventListener('abort', aborted);
      }
      assertCurrent();
      this.consumers.set(response.consumerId, consumer);
      this.producerToConsumer.set(producerId, response.consumerId);
      // Resume only after the receiver exists and this session is still active.
      await this.signaling.request(
        { type: 'resumeConsumer', consumerId: response.consumerId },
        'consumerResumed',
      );
      assertCurrent();
      if (consumer.closed) throw new Error('Consumer closed');
      console.log(`[media] consuming ${response.kind} from producer ${producerId}`);
      return consumer.track;
    } catch (error) {
      consumer?.close();
      if (this.consumers.get(response.consumerId) === consumer)
        this.consumers.delete(response.consumerId);
      this.consumerQualities.delete(response.consumerId);
      this.consumerSizeCaps.delete(response.consumerId);
      if (this.producerToConsumer.get(producerId) === response.consumerId)
        this.producerToConsumer.delete(producerId);
      if (isCurrent()) this.sendControl({ type: 'closeConsumer', consumerId: response.consumerId });
      throw error;
    }
  }

  /** Set preferred simulcast layers for a consumer */
  setPreferredLayers(consumerId: string, spatialLayer: number, temporalLayer?: number): void {
    const consumer = this.consumers.get(consumerId);
    if (!consumer || consumer.closed) return;
    this.sendControl({
      type: 'setConsumerPreferredLayers',
      consumerId,
      spatialLayer,
      ...(temporalLayer !== undefined && { temporalLayer }),
    });
  }

  /** Pause only this viewer's consumer; the publisher and other viewers are unaffected. */
  setConsumerHiddenByProducer(producerId: string, hidden: boolean): void {
    const consumerId = this.producerToConsumer.get(producerId);
    const consumer = consumerId ? this.consumers.get(consumerId) : undefined;
    if (!consumer || consumer.closed || consumer.paused === hidden) return;
    if (hidden) consumer.pause();
    else consumer.resume();
    this.sendControl({
      type: hidden ? 'pauseConsumer' : 'resumeConsumer',
      consumerId: consumer.id,
    });
  }

  /** Cap simulcast quality when layers exist. Auto leaves only the tile-size cap. */
  setConsumerQualityByProducer(producerId: string, quality: RemoteVideoQuality): boolean {
    const consumerId = this.producerToConsumer.get(producerId);
    if (!consumerId) return false;
    this.consumerQualities.set(consumerId, quality);
    return this.applyConsumerLayerCeiling(consumerId);
  }

  /**
   * Cap the spatial layer to what the tile can show (null lifts the cap). The
   * server still steps below the ceiling when the bandwidth estimate demands.
   */
  setConsumerSizeCapByProducer(producerId: string, maxSpatialLayer: number | null): boolean {
    const consumerId = this.producerToConsumer.get(producerId);
    if (!consumerId) return false;
    this.consumerSizeCaps.set(consumerId, maxSpatialLayer);
    return this.applyConsumerLayerCeiling(consumerId);
  }

  private applyConsumerLayerCeiling(consumerId: string): boolean {
    const consumer = this.consumers.get(consumerId);
    if (!consumer || consumer.closed || consumer.kind !== 'video') return false;
    const spatialLayers = Math.max(
      1,
      ...(consumer.rtpParameters.encodings ?? []).map((encoding) => {
        const match = /^[LS](\d+)T/.exec(encoding.scalabilityMode ?? '');
        return match ? Number(match[1]) : 1;
      }),
    );
    if (spatialLayers <= 1) return false;
    // The stricter of the viewer's manual choice and the tile-size cap; the
    // server still steps below it when the bandwidth estimate demands.
    const top = spatialLayers - 1;
    const manual = this.consumerQualities.get(consumerId) ?? 'auto';
    const chosen = manual === 'low' ? 0 : manual === 'medium' ? 1 : top;
    const sizeCap = this.consumerSizeCaps.get(consumerId);
    const cap = sizeCap === null || sizeCap === undefined ? top : Math.max(0, sizeCap);
    this.setPreferredLayers(consumer.id, Math.min(chosen, cap, top));
    return true;
  }

  /** Native reports stay local; the collector extracts only allowlisted numbers. */
  telemetrySources(pausedProducers: ReadonlySet<string>): TelemetryMediaSource[] {
    const result: TelemetryMediaSource[] = [];
    for (const [producerId, consumerId] of this.producerToConsumer) {
      const consumer = this.consumers.get(consumerId);
      if (!consumer) continue;
      result.push({
        key: consumer,
        track: consumer.track,
        kind: consumer.kind,
        active: () =>
          !this.closed &&
          !consumer.closed &&
          !consumer.paused &&
          !pausedProducers.has(producerId) &&
          consumer.track.readyState === 'live',
        getStats: () => this.readStats(consumer),
      });
    }
    return result;
  }

  private readStats(native: { getStats: () => Promise<RTCStatsReport> }): Promise<RTCStatsReport> {
    const previous = this.statsPending.get(native);
    if (previous) return previous;
    const pending = Promise.resolve().then(() => native.getStats());
    this.statsPending.set(native, pending);
    pending.then(
      () => {
        if (this.statsPending.get(native) === pending) this.statsPending.delete(native);
      },
      () => {
        if (this.statsPending.get(native) === pending) this.statsPending.delete(native);
      },
    );
    return pending;
  }

  callHealthSources(pausedProducers: ReadonlySet<string>): CallHealthSource[] {
    const result: CallHealthSource[] = this.telemetrySources(pausedProducers).map((source) => ({
      ...source,
      direction: 'receiving',
    }));
    for (const producer of [
      this.audioProducer,
      this.videoProducer,
      this.screenProducer,
      this.screenAudioProducer,
    ]) {
      if (!producer) continue;
      result.push({
        key: producer,
        direction: 'sending',
        kind: producer.kind,
        ...(producer.track ? { track: producer.track } : {}),
        active: () =>
          !this.closed &&
          !this.signalingSuspended &&
          !producer.closed &&
          !producer.paused &&
          [
            this.audioProducer,
            this.videoProducer,
            this.screenProducer,
            this.screenAudioProducer,
          ].includes(producer) &&
          producer.track?.readyState === 'live' &&
          !producer.track.muted,
        getStats: () => this.readStats(producer),
      });
    }
    return result;
  }

  callHealthTransportState(): Pick<
    CallHealthState,
    'microphone' | 'camera' | 'sharing' | 'sendState' | 'receiveState'
  > {
    const capture = (
      producer: mediasoupClient.types.Producer | null,
    ): 'off' | 'live' | 'interrupted' =>
      !producer || producer.closed || producer.paused
        ? 'off'
        : producer.track?.readyState === 'live' && !producer.track.muted
          ? 'live'
          : 'interrupted';
    return {
      microphone: capture(this.audioProducer),
      camera: capture(this.videoProducer),
      sharing: this.isScreenSharing,
      sendState: this.sendTransport?.connectionState ?? 'unknown',
      receiveState: this.recvTransport?.connectionState ?? 'unknown',
    };
  }

  /** Get a consumer's track by its associated producer ID */
  getConsumerTrackByProducer(producerId: string): MediaStreamTrack | null {
    const consumerId = this.producerToConsumer.get(producerId);
    if (!consumerId) return null;
    const consumer = this.consumers.get(consumerId);
    return consumer?.track ?? null;
  }

  /** Close and remove the consumer for a given producer */
  closeConsumerByProducer(producerId: string, notifyServer = true): void {
    const consumerId = this.producerToConsumer.get(producerId);
    if (!consumerId) return;
    this.pendingControls.delete(`consumer:${consumerId}`);
    this.pendingControls.delete(`layers:${consumerId}`);
    this.inFlightControls.delete(`layers:${consumerId}`);
    if (!notifyServer) this.inFlightControls.delete(`consumer:${consumerId}`);
    const consumer = this.consumers.get(consumerId);
    if (consumer) {
      consumer.close();
      this.consumers.delete(consumerId);
    }
    this.consumerQualities.delete(consumerId);
    this.consumerSizeCaps.delete(consumerId);
    this.producerToConsumer.delete(producerId);
    if (notifyServer) this.sendControl({ type: 'closeConsumer', consumerId });
  }

  /** Explicit receive-only recovery: wait for retirement before resubscribing. */
  async retireConsumerByProducer(producerId: string): Promise<void> {
    const generation = this.lifecycle;
    const transport = this.recvTransport;
    const current = () =>
      !this.closed &&
      !!transport &&
      !transport.closed &&
      generation === this.lifecycle &&
      transport === this.recvTransport;
    if (!current() || this.signalingSuspended || !this.signaling.connected)
      throw new Error('Media connection is not ready.');
    let retirement = this.consumerRetirements.get(producerId);
    if (!retirement) {
      const consumerId = this.producerToConsumer.get(producerId);
      if (!consumerId) return;
      if (this.consumerRetirements.size >= 256)
        throw new Error('Incoming media cleanup is still pending. Leave and rejoin to reset it.');
      retirement = { id: consumerId };
      this.consumerRetirements.set(producerId, retirement);
      this.closeConsumerByProducer(producerId, false);
    }
    if (retirement.task) return retirement.task;
    const owned = retirement;
    const task = this.signaling
      .request({ type: 'closeConsumer', consumerId: owned.id }, 'mediaControlApplied')
      .then(() => {
        if (!current()) throw new Error('Media session changed.');
        if (this.consumerRetirements.get(producerId) === owned)
          this.consumerRetirements.delete(producerId);
      })
      .finally(() => {
        if (owned.task === task) delete owned.task;
      });
    owned.task = task;
    return task;
  }

  /** Release a producer revoked by the server so it can be created again later. */
  closeLocalProducer(producerId: string): boolean {
    this.pendingControls.delete(`producer:${producerId}`);
    this.inFlightControls.delete(`producer:${producerId}`);
    if (this.audioProducer?.id === producerId) {
      this.cancelAudioActivation();
      const producer = this.audioProducer;
      this.audioProducer = null;
      producer.track?.stop();
      producer.close();
      this.stopLocalAudioTrack();
      return true;
    }
    if (this.videoProducer?.id === producerId) {
      this.videoVersion++;
      this.videoStarting = false;
      const producer = this.videoProducer;
      this.videoProducer = null;
      this.pendingVideoTrack?.stop();
      producer.track?.stop();
      producer.close();
      this.stopLocalVideoTrack();
      return true;
    }
    if (this.screenProducer?.id === producerId || this.screenAudioProducer?.id === producerId) {
      // Screen video and its optional audio share one capture session/control.
      this.stopScreenShare(producerId);
      return true;
    }
    return false;
  }

  /** Release local capture for server-side closures missed during a disconnected interval. */
  reconcileLocalProducers(producerIds: readonly string[]): boolean {
    const active = new Set(producerIds);
    for (const [key, message] of this.pendingControls) {
      if (message.type === 'closeProducer' && !active.has(message.producerId)) {
        this.pendingControls.delete(key);
        this.inFlightControls.delete(key);
      }
    }
    const localIds = [
      this.audioProducer?.id,
      this.videoProducer?.id,
      this.screenProducer?.id,
      this.screenAudioProducer?.id,
    ];
    let changed = false;
    for (const id of localIds) {
      if (id && !active.has(id)) changed = this.closeLocalProducer(id) || changed;
    }
    return changed;
  }

  getLocalStream(): MediaStream | null {
    return this.localStream;
  }

  /** Stop and release a local audio track */
  private stopLocalAudioTrack(): void {
    const track = this.localStream?.getAudioTracks()[0];
    if (track) {
      track.stop();
      this.localStream?.removeTrack(track);
    }
  }

  /** Stop and release a local video track (turns off camera light) */
  private stopLocalVideoTrack(): void {
    const track = this.localStream?.getVideoTracks()[0];
    if (track) {
      track.stop();
      this.localStream?.removeTrack(track);
    }
  }

  /** Re-capture camera and replace track on existing producer */
  private async recaptureVideo(
    deviceId?: string,
    canContinue: () => boolean = () => true,
  ): Promise<boolean> {
    const producer = this.videoProducer;
    if (!producer) return false;
    const version = ++this.videoVersion;
    const isCurrent = () =>
      !this.closed &&
      this.videoProducer === producer &&
      version === this.videoVersion &&
      canContinue();
    let track: MediaStreamTrack | undefined;
    let unwatchCapture: (() => void) | undefined;
    try {
      const stream = await captureMedia(
        {
          video: {
            ...captureConstraints(this.capturePreferences, 'video'),
            ...(deviceId && { deviceId: { exact: deviceId } }),
          },
        },
        isCurrent,
      );
      track = stream.getVideoTracks()[0];
      if (!track || !isCurrent()) return false;
      this.pendingVideoTrack = track;
      unwatchCapture = this.watchPendingCapture(track, 'video', isCurrent);
      if (!isCurrent()) return false;
      await producer.replaceTrack({ track });
      if (!isCurrent()) {
        // A native replacement already underway can retire the old track even
        // after the page hides. Do not leave an ended replacement marked live,
        // and never retire a newer user-requested camera operation.
        if (
          !this.closed &&
          this.videoProducer === producer &&
          version === this.videoVersion &&
          producer.track === track
        )
          this.localCaptureStopped('video');
        return false;
      }
      if (track.readyState === 'ended') {
        this.localCaptureStopped('video');
        return false;
      }
      this.stopLocalVideoTrack();
      if (!this.localStream) this.localStream = new MediaStream();
      this.localStream.addTrack(track);
      track = undefined;
      return true;
    } catch (error) {
      if (!isCurrent()) return false;
      throw error;
    } finally {
      unwatchCapture?.();
      if (this.pendingVideoTrack === track || isCurrent()) this.pendingVideoTrack = null;
      track?.stop();
    }
  }

  /** Toggle local audio — lazily captures mic on first call */
  async toggleAudio(): Promise<boolean> {
    if (this.audioRequested || this.audioEnabled) {
      this.muteAudio();
    } else {
      await this.unmuteAudio();
    }
    return this.audioEnabled;
  }

  /** Explicitly mute audio — stops mic track */
  muteAudio(): void {
    this.cancelAudioActivation();
    if (this.audioProducer && !this.audioProducer.paused) {
      this.audioProducer.pause();
      this.sendControl({ type: 'pauseProducer', producerId: this.audioProducer.id });
    }
    this.stopLocalAudioTrack();
  }

  /** Explicitly unmute audio — re-captures mic, lazily creates producer on first call */
  unmuteAudio(): Promise<void> {
    this.audioRequested = true;
    const version = ++this.audioVersion;
    const activation = this.audioActivation.catch(() => {}).then(() => this.activateAudio(version));
    this.audioActivation = activation;
    return activation;
  }

  private cancelAudioActivation(): void {
    this.audioVersion++;
    this.audioRequested = false;
    this.pendingAudioTrack?.stop();
  }

  /** Explicitly pause video — stops camera track */
  pauseVideo(): void {
    this.videoVersion++;
    this.videoStarting = false;
    this.pendingVideoTrack?.stop();
    if (this.videoProducer && !this.videoProducer.paused) {
      this.videoProducer.pause();
      this.sendControl({ type: 'pauseProducer', producerId: this.videoProducer.id });
      this.stopLocalVideoTrack();
    }
  }

  /** Explicitly unpause video — re-captures camera, lazily creates producer on first call */
  async unmuteVideo(): Promise<void> {
    const producer = this.videoProducer;
    if (!producer) {
      await this.ensureVideoProducer();
      return;
    }
    if (producer.paused) {
      if (!(await this.recaptureVideo()) || this.videoProducer !== producer) return;
      producer.resume();
      this.sendControl({ type: 'resumeProducer', producerId: producer.id });
    }
  }

  /** Toggle local video — lazily captures camera on first call */
  async toggleVideo(): Promise<boolean> {
    if (!this.videoProducer || this.videoProducer.paused) {
      await this.unmuteVideo();
    } else {
      this.pauseVideo();
    }
    return this.videoEnabled;
  }

  /** Switch to a different camera device */
  async switchCamera(deviceId: string): Promise<void> {
    this.setCapturePreferences({ ...this.capturePreferences, cameraDeviceId: deviceId });
    if (this.videoEnabled) await this.recaptureVideo(deviceId);
  }

  /** Switch to a different microphone device */
  async switchMic(deviceId: string): Promise<void> {
    this.setCapturePreferences({ ...this.capturePreferences, microphoneDeviceId: deviceId });
    if (!this.audioRequested && !this.audioEnabled) return;
    this.muteAudio();
    await this.unmuteAudio();
  }

  /** Serialize native sender changes and read the latest intent when each runs.
   * A late stop/restoration cannot undo a newer share's camera reservation.
   * This only changes existing encodings; it never captures or resumes a track. */
  private syncCameraPresentationBudget(): Promise<void> {
    const task = this.cameraPresentationPolicy
      .catch(() => {})
      .then(async () => {
        const producer = this.videoProducer;
        if (this.closed || !producer || producer.closed) return;
        try {
          await producer.setMaxSpatialLayer(
            this.screenBudgetActive ? PRESENTING_CAMERA_SPATIAL_LAYER : NORMAL_CAMERA_SPATIAL_LAYER,
          );
        } catch (error) {
          if (!this.closed && !producer.closed && producer === this.videoProducer) throw error;
        }
      });
    this.cameraPresentationPolicy = task;
    return task;
  }

  private restoreCameraPresentationBudget(): void {
    this.syncCameraPresentationBudget().catch(() => this.onControlErrorCb?.());
  }

  /** Start screen sharing — creates screen video producer (and optional audio) */
  async startScreenShare(): Promise<ScreenShareResult> {
    const transport = this.sendTransport;
    if (!transport) return { status: 'not_started', reason: 'not_ready' };
    if (this.screenProducer || this.screenStarting)
      return { status: 'not_started', reason: 'busy' };
    if (!navigator.mediaDevices?.getDisplayMedia)
      return { status: 'not_started', reason: 'unavailable' };
    const version = ++this.screenVersion;
    const mode = loadScreenPresentationMode();
    this.screenStarting = true;
    const isCurrent = () => version === this.screenVersion && transport === this.sendTransport;
    let stream: MediaStream | undefined;
    let started = false;
    let unwatchCapture: (() => void) | undefined;
    try {
      try {
        stream = await navigator.mediaDevices.getDisplayMedia(screenCaptureConstraints(mode));
      } catch (error) {
        if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
        const name = error instanceof Error ? error.name : '';
        // Browsers deliberately conflate picker dismissal and denied permission.
        const reason =
          name === 'NotAllowedError'
            ? 'cancelled_or_denied'
            : name === 'NotReadableError'
              ? 'not_readable'
              : name === 'NotFoundError'
                ? 'no_source'
                : name === 'InvalidStateError'
                  ? 'invalid_state'
                  : 'failed';
        return { status: 'not_started', reason };
      }
      if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
      this.pendingScreenStream = stream;
      const videoTrack = stream.getVideoTracks()[0];
      if (!videoTrack) return { status: 'not_started', reason: 'no_source' };
      // The browser can stop sharing before produce has adopted the track.
      // Watch from capture onward so pending audio and late producers are retired too.
      const onEnded = () => {
        if (isCurrent()) this.stopScreenShare();
      };
      videoTrack.addEventListener('ended', onEnded, { once: true });
      unwatchCapture = () => videoTrack.removeEventListener('ended', onEnded);
      if (videoTrack.readyState === 'ended') onEnded();
      if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };

      videoTrack.contentHint = screenContentHint(mode);
      this.screenBudgetActive = true;
      await this.syncCameraPresentationBudget();
      if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
      const codecs = this.device?.sendRtpCapabilities?.codecs ?? [];
      const vp9Svc = await supportsVp9ScreenSvc(codecs, mode);
      if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };

      const videoProducer = await transport.produce({
        track: videoTrack,
        ...screenEncodingOptions(mode, codecs, vp9Svc),
        appData: { source: 'screen' },
      });
      if (!isCurrent()) {
        videoProducer.close();
        this.sendControl({ type: 'closeProducer', producerId: videoProducer.id });
        return { status: 'not_started', reason: 'superseded' };
      }
      this.screenProducer = videoProducer;

      const audioTrack = stream.getAudioTracks()[0];
      this.setScreenAudio('not_provided');
      if (audioTrack) {
        const audioLive = () => audioTrack.readyState === 'live';
        const audioEnded = () => {
          if (!isCurrent()) return;
          const producer = this.screenAudioProducer;
          this.screenAudioProducer = null;
          producer?.close();
          if (producer) this.sendControl({ type: 'closeProducer', producerId: producer.id });
          this.setScreenAudio('ended');
        };
        audioTrack.addEventListener('ended', audioEnded, { once: true });
        this.unwatchScreenAudio = () => audioTrack.removeEventListener('ended', audioEnded);
        if (!audioLive()) audioEnded();
        else
          try {
            const audioProducer = await transport.produce({
              track: audioTrack,
              codecOptions: { opusMaxAverageBitrate: PRESENTATION_AUDIO_BITRATE, opusFec: true },
              appData: { source: 'screen-audio' },
            });
            if (!isCurrent() || !audioLive()) {
              audioProducer.close();
              this.sendControl({ type: 'closeProducer', producerId: audioProducer.id });
              if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
              this.setScreenAudio('ended');
            } else {
              this.screenAudioProducer = audioProducer;
              this.setScreenAudio('sharing');
            }
          } catch {
            audioTrack.stop();
            if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
            this.unwatchScreenAudio?.();
            this.unwatchScreenAudio = null;
            this.setScreenAudio('failed');
          }
      }
      if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
      started = true;
      return {
        status: 'started',
        audio: this.screenAudioState === 'off' ? 'not_provided' : this.screenAudioState,
      };
    } catch {
      if (!isCurrent()) return { status: 'not_started', reason: 'superseded' };
      this.stopScreenShare();
      return { status: 'not_started', reason: 'failed' };
    } finally {
      if (!started) {
        unwatchCapture?.();
        stream?.getTracks().forEach((track) => track.stop());
      }
      if (isCurrent()) {
        this.screenStarting = false;
        this.pendingScreenStream = null;
        if (!started) {
          this.screenBudgetActive = false;
          this.restoreCameraPresentationBudget();
        }
      }
    }
  }

  /** Stop screen sharing — closes producers and notifies server.
   *  Uses null-then-act pattern to prevent duplicate closeProducer messages
   *  when browser "Stop sharing" and user click race. */
  stopScreenShare(revokedProducerId?: string): void {
    this.cancelScreenStart();
    const sp = this.screenProducer;
    const sap = this.screenAudioProducer;
    this.screenProducer = null;
    this.screenAudioProducer = null;
    this.screenBudgetActive = false;
    this.restoreCameraPresentationBudget();
    this.unwatchScreenAudio?.();
    this.unwatchScreenAudio = null;
    this.setScreenAudio('off');

    if (sp) {
      const track = sp.track;
      if (track) track.stop();
      sp.close();
      if (sp.id !== revokedProducerId) {
        this.sendControl({ type: 'closeProducer', producerId: sp.id });
      }
    }
    if (sap) {
      const track = sap.track;
      if (track) track.stop();
      sap.close();
      if (sap.id !== revokedProducerId) {
        this.sendControl({ type: 'closeProducer', producerId: sap.id });
      }
    }
    this.onScreenShareStoppedCb?.();
  }

  private cancelScreenStart(): void {
    this.screenVersion++;
    this.screenStarting = false;
    this.pendingScreenStream?.getTracks().forEach((track) => track.stop());
    this.pendingScreenStream = null;
  }

  get isScreenSharing(): boolean {
    return this.screenProducer !== null && !this.screenProducer.closed;
  }

  close(): void {
    this.closed = true;
    this.receiveVersion++;
    this.receiveAbort.abort();
    clearInterval(this.cameraTimer);
    this.pendingControls.clear();
    this.inFlightControls.clear();
    this.lifecycle++;
    this.cancelAudioActivation();
    this.videoVersion++;
    this.videoStarting = false;
    this.pendingVideoTrack?.stop();
    this.unwatchScreenAudio?.();
    this.unwatchScreenAudio = null;
    this.setScreenAudio('off');
    this.cancelScreenStart();
    // Clear ICE restart timers
    for (const timer of this.iceRestartTimers.values()) {
      clearTimeout(timer);
    }
    this.iceRestartTimers.clear();

    for (const consumer of this.consumers.values()) {
      consumer.close();
    }
    this.consumers.clear();
    this.producerToConsumer.clear();
    this.consumerRetirements.clear();
    this.consumerQualities.clear();
    this.consumerSizeCaps.clear();

    this.audioProducer?.close();
    this.videoProducer?.close();
    this.screenProducer?.close();
    this.screenAudioProducer?.close();
    this.audioProducer = null;
    this.videoProducer = null;
    this.screenProducer = null;
    this.screenAudioProducer = null;

    this.sendTransport?.close();
    this.recvTransport?.close();
    this.sendTransport = null;
    this.recvTransport = null;
    this.device = null;

    // Stop local tracks
    if (this.localStream) {
      for (const track of this.localStream.getTracks()) {
        track.stop();
      }
      this.localStream = null;
    }
  }
}
