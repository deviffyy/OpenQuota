import { checkForApplicationUpdates, installApplicationUpdate, openUpdatePage } from './backend';
import { SvelteDate } from 'svelte/reactivity';
import { english, type Translate } from './i18n';
import type { UpdateChannel, UpdateFailure, UpdateProgress, UpdateStatus } from './types';

const USAGE_REFRESH_INTERVAL_MS = 5 * 60_000;

export class UpdateController {
  status = $state<UpdateStatus | null>(null);
  error = $state<UpdateFailure | null>(null);
  checking = $state(false);
  installing = $state(false);
  progress = $state<UpdateProgress | null>(null);
  #channel: UpdateChannel = 'stable';
  #revision = 0;

  setChannel(channel: UpdateChannel) {
    if (channel === this.#channel) return;
    this.#channel = channel;
    this.#revision++;
    this.status = null;
    this.error = null;
  }

  async check(
    manual: boolean,
    onChecked: (checkedAt: string) => void,
    onMessage: (message: string) => void,
  ) {
    if (this.checking || this.installing) return;
    this.checking = true;
    const revision = this.#revision;
    if (manual) this.error = null;
    try {
      const status = await checkForApplicationUpdates();
      if (revision !== this.#revision || (status.channel ?? 'stable') !== this.#channel) return;
      this.status = status;
      onChecked(new SvelteDate().toISOString());
      if (manual) onMessage(updateCheckMessage(status));
    } catch (error) {
      if (manual && revision === this.#revision)
        this.error = updateFailure(error, 'Updates could not be checked.');
    } finally {
      this.checking = false;
    }
  }

  async install() {
    if (
      this.installing ||
      this.checking ||
      !this.status?.available ||
      !this.status.version ||
      !this.status.installable
    )
      return;
    this.installing = true;
    this.progress = { phase: 'downloading', downloaded: 0, total: null, percent: null };
    this.error = null;
    try {
      await installApplicationUpdate(this.#channel, this.status.version);
    } catch (error) {
      this.error = updateFailure(error, 'The update could not be installed.');
      if (this.error.code === 'offer_changed') this.status = null;
      this.installing = false;
      this.progress = null;
    }
  }

  async openDownloadPage() {
    try {
      await openUpdatePage();
    } catch (error) {
      this.error = updateFailure(error, 'The OpenQuota download page could not be opened.');
    }
  }

  setProgress(progress: UpdateProgress) {
    this.progress = progress;
  }
}

export function nextUpdateLabel(value: string | undefined, now: number, t: Translate = english) {
  if (!value) return t('Waiting for first update');
  const timestamp = Date.parse(value);
  if (Number.isNaN(timestamp)) return t('Next update unavailable');
  const remaining = Math.min(
    USAGE_REFRESH_INTERVAL_MS,
    Math.max(0, timestamp + USAGE_REFRESH_INTERVAL_MS - now),
  );
  const seconds = Math.ceil(remaining / 1000);
  return seconds >= 60
    ? t('Next update in {count}m', { count: Math.ceil(seconds / 60) })
    : t('Next update in {count}s', { count: seconds });
}

export function updateFailure(error: unknown, fallback: string): UpdateFailure {
  if (error && typeof error === 'object') {
    const candidate = error as Partial<UpdateFailure>;
    if (typeof candidate.message === 'string') {
      return {
        code: typeof candidate.code === 'string' ? candidate.code : 'update_failed',
        message: candidate.message,
        action: typeof candidate.action === 'string' ? candidate.action : 'Try again later.',
        retryable: candidate.retryable !== false,
      };
    }
  }
  return {
    code: 'update_failed',
    message: typeof error === 'string' ? error : fallback,
    action: 'Try again or download the installer from the release page.',
    retryable: true,
  };
}

function updateCheckMessage(status: UpdateStatus) {
  if (!status.available) return `OpenQuota ${status.currentVersion} is up to date.`;
  return status.version
    ? `OpenQuota ${status.version} is available.`
    : 'An OpenQuota update is available.';
}
