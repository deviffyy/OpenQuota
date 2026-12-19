<script lang="ts">
  import type { PanelHeightMode } from './backend';
  import { useTranslations, type Message } from './i18n';
  import Icon from './Icon.svelte';
  import type { DesktopPlatform } from './platform';
  import SelectMenu from './SelectMenu.svelte';
  import type {
    AppSettings,
    NotificationPreferences,
    SettingsViewState,
    UpdateFailure,
  } from './types';

  interface Props {
    settingsView: SettingsViewState;
    platform: DesktopPlatform;
    panelHeightMode: PanelHeightMode;
    onChange: (settings: AppSettings) => void;
    onPanelHeightModeChange: (mode: PanelHeightMode) => void;
    onRequestNotifications: () => void;
    onOpenNotificationSettings: () => void;
    updateError: UpdateFailure | null;
    checkingUpdate: boolean;
    onCheckForUpdates: () => void;
    onCustomize: () => void;
    onCopyLogPath: () => Promise<void>;
    onOpenLogFolder: () => Promise<void>;
    onResetAllSettings: () => void;
  }
  let {
    settingsView,
    platform,
    panelHeightMode,
    onChange,
    onPanelHeightModeChange,
    onRequestNotifications,
    onOpenNotificationSettings,
    updateError,
    checkingUpdate,
    onCheckForUpdates,
    onCustomize,
    onCopyLogPath,
    onOpenLogFolder,
    onResetAllSettings,
  }: Props = $props();
  const t = useTranslations();
  let recording = $state(false);
  let logActionError = $state<Message | null>(null);
  const settings = $derived(settingsView.settings);
  const revealLogLabel = $derived(
    platform === 'macos'
      ? t('Reveal in Finder')
      : platform === 'windows'
        ? t('Reveal in File Explorer')
        : t('Open Containing Folder'),
  );
  const anyNotificationEnabled = $derived(
    settings.notifications.almostOut ||
      settings.notifications.cuttingItClose ||
      settings.notifications.willRunOut,
  );
  const notificationsNeedAttention = $derived(
    anyNotificationEnabled && settingsView.notificationPermission !== 'granted',
  );

  function patch(value: Partial<AppSettings>) {
    onChange({ ...settings, ...value });
  }
  function patchNotification(key: keyof NotificationPreferences, enabled: boolean) {
    patch({ notifications: { ...settings.notifications, [key]: enabled } });
    if (enabled && settingsView.notificationPermission === 'prompt') onRequestNotifications();
  }
  async function copyLogPath() {
    try {
      await onCopyLogPath();
      logActionError = null;
    } catch {
      logActionError = "Couldn't copy the log path to the clipboard.";
    }
  }
  async function revealLogFile() {
    try {
      await onOpenLogFolder();
      logActionError = null;
    } catch {
      logActionError = "Couldn't reveal the log file.";
    }
  }
  function record(event: KeyboardEvent) {
    if (!recording) return;
    if (event.key === 'Tab') {
      recording = false;
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    if (event.key === 'Escape') {
      recording = false;
      return;
    }
    if (event.key === 'Delete' || event.key === 'Backspace') {
      patch({ globalShortcut: null });
      recording = false;
      return;
    }
    if (
      !(event.ctrlKey || event.altKey || event.metaKey) ||
      ['Control', 'Alt', 'Meta', 'Shift'].includes(event.key)
    )
      return;
    const modifiers = [
      event.ctrlKey && 'Ctrl',
      event.altKey && 'Alt',
      event.shiftKey && 'Shift',
      event.metaKey && 'Super',
    ].filter(Boolean);
    const key = event.code.startsWith('Key')
      ? event.code.slice(3)
      : event.code.startsWith('Digit')
        ? event.code.slice(5)
        : event.key.length === 1
          ? event.key.toUpperCase()
          : event.key;
    patch({ globalShortcut: [...modifiers, key].join('+') });
    recording = false;
  }
</script>

<section class="screen settings-screen" aria-label={t('Settings')}>
  {#if settingsView.integrationError}<p class="notice" role="alert">
      {settingsView.integrationError}
    </p>{/if}

  {#if settingsView.platformSummary}<div class="settings-section">
      <h2>Linux</h2>
      <div class="setting-row">
        <span><b>{t('Desktop Integration')}</b><small>{settingsView.platformSummary}</small></span>
      </div>
    </div>{/if}

  <div class="settings-section">
    <h2>{t('General')}</h2>
    <div class="setting-row">
      <span><b>{t('Language')}</b></span>
      <SelectMenu
        label={t('Language')}
        value={settings.language ?? 'en'}
        options={[
          { value: 'en', label: 'English' },
          { value: 'tr', label: 'Türkçe' },
          { value: 'zh-CN', label: '简体中文' },
        ]}
        onChange={(language) =>
          patch({ language: language === 'tr' || language === 'zh-CN' ? language : 'en' })}
      />
    </div>
    <label class="setting-row"
      ><span
        ><b>{t('Hide Account Names')}</b><small
          >{t('Use anonymous labels in the panel, tray, alerts and shared images.')}</small
        ></span
      ><input
        type="checkbox"
        checked={settings.hideAccountNames}
        onchange={(event) => patch({ hideAccountNames: event.currentTarget.checked })}
      /></label
    >
    <label class="setting-row"
      ><span><b>{t('Show Total Spend')}</b></span><input
        type="checkbox"
        checked={settings.showTotalSpend}
        onchange={(event) => patch({ showTotalSpend: event.currentTarget.checked })}
      /></label
    >
    <label class="setting-row"
      ><span><b>{t('Launch at Login')}</b></span><input
        type="checkbox"
        checked={settings.launchAtLogin}
        onchange={(event) => patch({ launchAtLogin: event.currentTarget.checked })}
      /></label
    >
    <div class="setting-row">
      <span><b>{t('Global Shortcut')}</b></span>
      <div class="shortcut-field">
        <button
          class:recording
          type="button"
          aria-pressed={recording}
          aria-describedby="shortcut-recording-help"
          data-tooltip={t('Open OpenQuota from anywhere')}
          onclick={() => (recording = !recording)}
          onkeydown={record}
          onblur={() => (recording = false)}
          >{recording
            ? t('Type Shortcut…')
            : (settings.globalShortcut ?? t('Record Shortcut'))}</button
        >{#if settings.globalShortcut}<button
            type="button"
            class="clear-shortcut"
            aria-label={t('Clear global shortcut')}
            onclick={() => patch({ globalShortcut: null })}
            ><Icon name="close" size={10} strokeWidth={2.2} /></button
          >{/if}
      </div>
      <small id="shortcut-recording-help" class="sr-only"
        >{t(
          'Activate to record. While recording, press a modifier shortcut to save it, Delete to clear it, or Escape to cancel.',
        )}</small
      >
    </div>
  </div>

  <div class="settings-section">
    <h2>{t('Appearance')}</h2>
    {#if platform === 'macos'}
      <div class="setting-row">
        <span><b>{t('Icon Style')}</b></span><SelectMenu
          label={t('Icon Style')}
          value={settings.menuBarStyle}
          options={[
            { value: 'text', label: t('Text') },
            { value: 'bars', label: t('Bars') },
          ]}
          onChange={(value) => patch({ menuBarStyle: value as AppSettings['menuBarStyle'] })}
        />
      </div>
    {/if}
    <div class="setting-row">
      <span><b>{t('Theme')}</b></span><SelectMenu
        label={t('Theme')}
        value={settings.theme}
        options={[
          { value: 'system', label: t('System') },
          { value: 'light', label: t('Light') },
          { value: 'dark', label: t('Dark') },
        ]}
        onChange={(value) => patch({ theme: value as AppSettings['theme'] })}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('Density')}</b></span><SelectMenu
        label={t('Density')}
        value={settings.density}
        options={[
          { value: 'default', label: t('Default') },
          { value: 'compact', label: t('Compact') },
        ]}
        onChange={(value) => patch({ density: value as AppSettings['density'] })}
      />
    </div>
    <label class="setting-row"
      ><span><b>{t('Reduce Animations')}</b></span><input
        type="checkbox"
        checked={settings.reduceAnimations}
        onchange={(event) => patch({ reduceAnimations: event.currentTarget.checked })}
      /></label
    >
    {#if settingsView.trayAvailable}
      <div class="setting-row">
        <span><b>{t('Window Mode')}</b></span><SelectMenu
          label={t('Window Mode')}
          value={settings.windowMode}
          options={[
            { value: 'popup', label: t('Tray Popup') },
            { value: 'floating', label: t('Floating Window') },
          ]}
          onChange={(value) => patch({ windowMode: value as AppSettings['windowMode'] })}
        />
      </div>
    {/if}
    <div class="setting-row">
      <span><b>{t('Panel Height')}</b></span><SelectMenu
        label={t('Panel Height')}
        value={panelHeightMode}
        options={[
          { value: 'automatic', label: t('Automatic') },
          { value: 'manual', label: t('Manual') },
        ]}
        onChange={(value) => onPanelHeightModeChange(value as PanelHeightMode)}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('Time Format')}</b></span><SelectMenu
        label={t('Time Format')}
        value={settings.timeFormat}
        options={[
          { value: 'system', label: t('Auto') },
          { value: 'twelveHour', label: t('12-hour') },
          { value: 'twentyFourHour', label: t('24-hour') },
        ]}
        onChange={(value) => patch({ timeFormat: value as AppSettings['timeFormat'] })}
      />
    </div>
  </div>

  <div class="settings-section">
    <h2>{t('Usage Display')}</h2>
    <div class="setting-row">
      <span><b>{t('Show Usage As')}</b></span><SelectMenu
        label={t('Show Usage As')}
        value={settings.usageDisplay}
        options={[
          { value: 'left', label: t('Left') },
          { value: 'used', label: t('Used') },
        ]}
        onChange={(value) => patch({ usageDisplay: value as AppSettings['usageDisplay'] })}
      />
    </div>
    <div class="setting-row">
      <span><b>{t('Reset Times')}</b></span><SelectMenu
        label={t('Reset Times')}
        value={settings.resetDisplay}
        options={[
          { value: 'countdown', label: t('Countdown') },
          { value: 'exact', label: t('Exact Time') },
        ]}
        onChange={(value) => patch({ resetDisplay: value as AppSettings['resetDisplay'] })}
      />
    </div>
    <label class="setting-row"
      ><span
        ><b>{t('Always Show Pacing')}</b><i
          class="setting-info"
          data-tooltip={t("Show how you're pacing on every metric, not just ones near their limit")}
          aria-label={t("Show how you're pacing on every metric, not just ones near their limit")}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.alwaysShowPacing}
        onchange={(event) => patch({ alwaysShowPacing: event.currentTarget.checked })}
      /></label
    >
  </div>

  <div class="settings-section">
    <h2>
      {t('Notifications')}
      {#if notificationsNeedAttention}<span class="permission-warning">!</span>{/if}
    </h2>
    <label class="setting-row"
      ><span
        ><b>{t('Almost Out')}</b><i
          class="setting-info"
          data-tooltip={t('Alert when a limit drops below 10% remaining.')}
          aria-label={t('Alert when a limit drops below 10% remaining.')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.notifications.almostOut}
        onchange={(event) => patchNotification('almostOut', event.currentTarget.checked)}
      /></label
    >
    <label class="setting-row"
      ><span
        ><b>{t('Cutting It Close')}</b><i
          class="setting-info"
          data-tooltip={t('Alert when a limit is projected to finish with little left.')}
          aria-label={t('Alert when a limit is projected to finish with little left.')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.notifications.cuttingItClose}
        onchange={(event) => patchNotification('cuttingItClose', event.currentTarget.checked)}
      /></label
    >
    <label class="setting-row"
      ><span
        ><b>{t('Will Run Out')}</b><i
          class="setting-info"
          data-tooltip={t('Alert when a limit is projected to finish before it resets.')}
          aria-label={t('Alert when a limit is projected to finish before it resets.')}
          ><Icon name="about" size={12} strokeWidth={1.8} /></i
        ></span
      ><input
        type="checkbox"
        checked={settings.notifications.willRunOut}
        onchange={(event) => patchNotification('willRunOut', event.currentTarget.checked)}
      /></label
    >
    {#if notificationsNeedAttention}
      <div class="notification-actions">
        <div class="notification-attention" role="status">
          <span
            ><b
              >{settingsView.notificationPermission === 'denied'
                ? t('Notifications are blocked')
                : t('Permission is required')}</b
            ><small
              >{settingsView.notificationPermission === 'denied'
                ? t('Enable OpenQuota notifications in system settings.')
                : t('Allow notifications to receive the alerts selected above.')}</small
            ></span
          >
          <button
            class="secondary-button"
            type="button"
            onclick={settingsView.notificationPermission === 'denied'
              ? onOpenNotificationSettings
              : onRequestNotifications}
            >{settingsView.notificationPermission === 'denied'
              ? t('Open Settings')
              : t('Allow')}</button
          >
        </div>
      </div>
    {/if}
  </div>

  <div class="settings-section">
    <h2>{t('Advanced')}</h2>
    <div class="setting-row">
      <span><b>{t('Log Level')}</b></span><SelectMenu
        label={t('Log Level')}
        value={settings.logLevel}
        options={[
          { value: 'error', label: t('Error') },
          { value: 'warn', label: t('Warning') },
          { value: 'info', label: t('Info') },
          { value: 'debug', label: t('Debug') },
        ]}
        onChange={(value) => patch({ logLevel: value as AppSettings['logLevel'] })}
      />
    </div>
    <div class="setting-row setting-row--button">
      <button class="secondary-button settings-wide-button" type="button" onclick={copyLogPath}
        >{t('Copy Log Path')}</button
      >
    </div>
    <div class="setting-row setting-row--button">
      <button class="secondary-button settings-wide-button" type="button" onclick={revealLogFile}
        >{revealLogLabel}</button
      >
    </div>
    {#if logActionError}<p class="settings-note log-action-error" role="alert">
        {t(logActionError)}
      </p>{/if}
    <div class="setting-row setting-row--button">
      <button
        class="secondary-button settings-wide-button settings-reset-button"
        type="button"
        onclick={onResetAllSettings}>{t('Reset All Settings…')}</button
      >
    </div>
  </div>

  <div class="settings-section">
    <h2>{t('Updates')}</h2>
    <div class="setting-row">
      <span><b>{t('Update Channel')}</b></span>
      <SelectMenu
        label={t('Update Channel')}
        value={settings.updateChannel ?? 'stable'}
        options={[
          { value: 'stable', label: t('Stable') },
          { value: 'beta', label: t('Beta') },
        ]}
        onChange={(value) => {
          if (value === (settings.updateChannel ?? 'stable')) return;
          patch({
            updateChannel: value === 'beta' ? 'beta' : 'stable',
            lastUpdateCheckAt: null,
            dismissedUpdateVersion: null,
          });
        }}
      />
    </div>
    {#if settings.updateChannel === 'beta'}
      <p class="settings-note">
        {t('Includes preview builds. Switching back to Stable waits for a newer stable release.')}
      </p>
    {/if}
    <label class="setting-row"
      ><span><b>{t('Check for Updates Automatically')}</b></span><input
        type="checkbox"
        checked={settings.autoCheckUpdates}
        onchange={(event) => patch({ autoCheckUpdates: event.currentTarget.checked })}
      /></label
    >
    <div class="setting-row setting-row--button">
      <button
        type="button"
        class="secondary-button settings-wide-button"
        disabled={checkingUpdate}
        onclick={onCheckForUpdates}
        >{checkingUpdate ? t('Checking…') : t('Check for Updates…')}</button
      >
    </div>
    {#if updateError}<div class="settings-update-error" role="alert">
        <b>{updateError.message}</b><small>{updateError.action}</small>
      </div>{/if}
  </div>

  <button class="screen-cross-link" type="button" aria-label={t('Customize')} onclick={onCustomize}>
    <Icon name="sliders" size={17} />
    <span><b>{t('Customize')}</b><small>{t("Choose what's visible and where")}</small></span>
    <Icon name="chevron-right" size={13} strokeWidth={2.2} />
  </button>
</section>

<style>
  :global {
    .settings-section {
      margin-bottom: 10px;
    }

    .setting-row {
      display: flex;
      min-height: 40px;
      align-items: center;
      justify-content: space-between;
      gap: 10px;
      padding: 6px 10px;
      border-top: 1px solid var(--separator);
      font-size: 11px;
    }

    .settings-section h2 + .setting-row {
      border-top: 0;
    }

    .setting-row > span {
      display: flex;
      min-width: 0;
      flex-direction: column;
      gap: 1px;
    }

    .setting-row b {
      font-weight: 550;
    }

    .setting-row small {
      color: var(--secondary);
      font-size: 9px;
      line-height: 12px;
    }

    input[type='checkbox'] {
      width: 15px;
      height: 15px;
      accent-color: var(--meter-fill);
    }

    input[type='checkbox']:focus-visible {
      outline: 2px solid var(--meter-fill);
      outline-offset: 2px;
    }

    .settings-reset-button {
      color: var(--error);
    }

    .shortcut-field {
      display: flex;
      align-items: center;
      gap: 3px;
    }

    .shortcut-field button {
      max-width: 115px;
      padding: 4px 7px;
      overflow: hidden;
      border: 1px solid var(--separator);
      border-radius: 6px;
      color: var(--secondary);
      background: var(--tray);
      font-family: ui-monospace, monospace;
      font-size: 12px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .shortcut-field button.recording {
      border-color: var(--meter-fill);
      color: var(--text);
    }

    .shortcut-field .clear-shortcut {
      display: grid;
      width: 24px;
      height: 24px;
      padding: 0;
      color: var(--secondary);
      font-family: inherit;
      place-items: center;
    }

    .shortcut-field .clear-shortcut:hover,
    .shortcut-field .clear-shortcut:focus-visible {
      outline: none;
      color: var(--text);
      background: var(--button-hover);
    }

    .secondary-button {
      flex: 0 0 auto;
      padding: 4px 8px;
      border: 1px solid var(--separator);
      border-radius: 6px;
      color: var(--text);
      background: var(--tray);
      font-size: 12px;
      font-weight: 500;
    }

    .secondary-button:disabled {
      opacity: 0.55;
    }

    .permission-warning {
      display: inline-grid;
      width: 13px;
      height: 13px;
      margin-left: 3px;
      border-radius: 50%;
      color: white;
      background: var(--warning);
      font-size: 8px;
      place-items: center;
    }

    .settings-note,
    .version-row {
      margin: 0;
      padding: 6px 10px 9px;
      color: var(--warning);
      font-size: 9px;
    }

    .version-row {
      padding: 3px 0 8px;
      color: var(--tertiary);
      text-align: center;
    }

    .settings-section {
      margin-bottom: 14px;
      overflow: visible;
      background: transparent;
    }

    .settings-section > .setting-row {
      border-top: 0;
      background: var(--card);
    }

    .settings-section > h2 + .setting-row {
      border-radius: 12px 12px 0 0;
    }

    .settings-section > .setting-row:last-child,
    .settings-section > .settings-note:last-child {
      border-radius: 0 0 12px 12px;
    }

    .settings-section > h2 + .setting-row:last-child {
      border-radius: 12px;
    }

    .setting-row {
      min-height: 40px;
      padding: 9px 12px;
      border: 0;
      font-size: 13px;
    }

    .setting-row b {
      font-weight: 400;
    }

    .setting-row .select-menu__trigger {
      font-size: 13px;
    }

    .setting-row small {
      font-size: 10px;
      line-height: 12px;
    }

    input[type='checkbox'] {
      width: 28px;
      height: 16px;
      flex: 0 0 auto;
      margin: 0;
      appearance: none;
      border-radius: 9px;
      background: var(--meter-track);
      cursor: pointer;
      transition: background-color 160ms ease;
    }

    input[type='checkbox']::after {
      display: block;
      width: 12px;
      height: 12px;
      margin: 2px;
      border-radius: 50%;
      background: white;
      box-shadow: 0 1px 2px rgba(0, 0, 0, 0.3);
      content: '';
      transition: transform 160ms ease;
    }

    input[type='checkbox']:checked {
      background: var(--meter-fill);
    }

    input[type='checkbox']:checked::after {
      transform: translateX(12px);
    }

    .version-row {
      font-size: 10px;
    }

    .setting-row > span:has(.setting-info) {
      align-items: center;
      flex-direction: row;
      gap: 6px;
    }

    .setting-info {
      display: inline-grid;
      flex: 0 0 auto;
      color: var(--secondary);
      font-style: normal;
      place-items: center;
    }

    .setting-row--button {
      display: block;
    }

    .settings-wide-button {
      width: 100%;
      min-height: 28px;
      font-size: 12px;
    }

    .settings-note.log-action-error {
      background: var(--card);
    }

    .notification-actions {
      padding: 8px 12px 10px;
      border-top: 1px solid var(--separator);
      border-radius: 0 0 12px 12px;
      background: var(--card);
    }

    .notification-attention {
      display: flex;
      align-items: center;
      gap: 10px;
      color: var(--warning);
    }

    .notification-attention > span {
      display: flex;
      min-width: 0;
      flex: 1;
      flex-direction: column;
      gap: 2px;
    }

    .notification-attention b {
      font-size: 11px;
      font-weight: 600;
      line-height: 13px;
    }

    .notification-attention small {
      color: var(--secondary);
      font-size: 9px;
      line-height: 12px;
    }

    .notification-attention .secondary-button {
      flex: 0 0 auto;
    }

    .settings-update-error {
      display: flex;
      flex-direction: column;
      gap: 2px;
      margin: 0 12px 8px;
      padding: 8px;
      border-radius: 8px;
      color: var(--error);
      background: var(--error-bg);
    }

    .settings-update-error b {
      font-size: 11px;
      line-height: 14px;
    }

    .settings-update-error small {
      color: var(--error);
      font-size: 9px;
      line-height: 12px;
    }

    :root[data-density='compact'] .setting-row {
      gap: 8px;
      padding-right: 10px;
      padding-left: 10px;
    }

    :root[data-density='compact'] .screen-cross-link {
      min-height: 42px;
      margin-top: 8px;
    }
  }
</style>
