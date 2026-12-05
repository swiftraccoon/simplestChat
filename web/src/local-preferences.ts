import type { AuthManager } from './auth';

export const MEDIA_SHORTCUTS = 'simplestchat.mediaShortcuts';

/** Browser-local preferences remain usable when storage is blocked or full. */
export function createLocalPreferences(storage: () => Pick<Storage, 'getItem' | 'setItem'>) {
  const memory = new Map<string, string>();
  return {
    readLocalPreference(key: string): string | null {
      if (memory.has(key)) return memory.get(key) ?? null;
      try {
        return storage().getItem(key);
      } catch {
        return null;
      }
    },
    writeLocalPreference(key: string, value: string): void {
      memory.set(key, value);
      try {
        storage().setItem(key, value);
      } catch {
        /* Keep the value for this tab. */
      }
    },
    clear(): void {
      memory.clear();
    },
  };
}

/** Clears app preferences while preserving the credential-free cross-tab change marker. */
export function forgetThisDevice(storage: Pick<Storage, 'length' | 'key' | 'removeItem'>): void {
  const keys: string[] = [];
  for (let index = 0; index < storage.length; index++) {
    const key = storage.key(index);
    if (key !== null) keys.push(key);
  }
  for (const key of keys)
    if (
      key.startsWith('simplestchat.') ||
      ['displayName', 'micMode', 'layout', 'panelPreferences', 'reliabilityTelemetry'].includes(key)
    )
      storage.removeItem(key);
}

interface SignOutContext {
  readonly auth: Pick<AuthManager, 'logout' | 'isLoggedIn'>;
  readonly nameInput: Pick<HTMLInputElement, 'value'>;
  accountEpoch: () => number;
  clearPreferences: () => void;
  forgetDevice: () => void;
  showNotice: (message: string, acknowledge: () => void) => void;
  reload: () => void;
}

/** A replacement identity retires cleanup and any pending reload. */
export async function signOutAndForget(context: SignOutContext): Promise<void> {
  const epoch = context.accountEpoch();
  const outcome = await context.auth.logout();
  const stillSignedOut = (): boolean =>
    !context.auth.isLoggedIn && context.accountEpoch() === epoch + 1;
  if (!stillSignedOut()) return;
  context.clearPreferences();
  context.nameInput.value = '';
  const storageFailure =
    'This browser prevented clearing saved app data. Clear site data in your browser settings.';
  let cleared = true;
  try {
    context.forgetDevice();
  } catch {
    cleared = false;
  }
  if (outcome === 'no-credential') {
    const message =
      'You are signed out on this device. The server could not confirm that your session ended. Sign in and open Sign-in & security, then Signed-in sessions, to end any remaining session.';
    context.showNotice(cleared ? message : `${message} ${storageFailure}`, () => {
      if (stillSignedOut()) context.reload();
    });
    return;
  }
  if (!cleared) throw new Error(`Signed out. ${storageFailure}`);
  context.reload();
}
