import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type {
  ApiKeyMutationOutcome,
  AppSettings,
  BootstrapState,
  ProviderApiKeyState,
  ResetClaimOutcome,
  ResetTarget,
  ProfileActivity,
  ActivityBreakdown,
  SettingsViewState,
  UpdateProgress,
  UpdateStatus,
  UsageViewState,
} from './types';

type StopListening = () => void;
type PayloadHandler<T> = (payload: T) => void;
export type PanelResizeEdge = 'top' | 'bottom';
export type PanelHeightMode = 'automatic' | 'manual';

function onEvent<T>(name: string, handler: PayloadHandler<T>): Promise<StopListening> {
  return listen<T>(name, (event) => handler(event.payload));
}

export function getBootstrapState() {
  return invoke<BootstrapState>('get_bootstrap_state');
}

export function signInCli(
  family: string,
  providerId: string | undefined,
  options: { host?: string; useCode?: boolean },
) {
  return invoke<BootstrapState | null>('sign_in_cli', {
    family,
    providerId: providerId ?? null,
    ...options,
  });
}

export function signInCodex(providerId?: string) {
  return invoke<BootstrapState | null>('sign_in_codex', { providerId: providerId ?? null });
}

export type LoginPrompt = {
  id: string;
  code: string | null;
  opened: boolean;
  canOpenClaude?: boolean;
};

export function accountSignInLink(id: string, open: boolean) {
  return invoke<string | null>('account_sign_in_link', { id, open });
}

export function submitSignInCode(id: string, code: string) {
  return invoke<void>('submit_sign_in_code', { id, code });
}

export function onAccountLoginPrompt(handler: PayloadHandler<LoginPrompt>) {
  return listen<LoginPrompt>('account-login-prompt', (event) => handler(event.payload), {
    target: 'main',
  });
}

export function signInCodexWithDevice(providerId?: string) {
  return invoke<BootstrapState | null>('sign_in_codex', {
    providerId: providerId ?? null,
    deviceCode: true,
  });
}

export function cancelAccountSignIn() {
  return invoke<boolean>('cancel_account_sign_in');
}

export function addCodexProfile() {
  return invoke<BootstrapState | null>('add_codex_profile');
}

export function saveCopilotOrganization(token: string, organization?: string, providerId?: string) {
  return invoke<BootstrapState>('save_copilot_organization', {
    token,
    organization: organization ?? null,
    providerId: providerId ?? null,
  });
}

export function listCopilotLogins() {
  return invoke<string[]>('list_copilot_logins').catch(() => []);
}

export function addCopilotAccount(login: string) {
  return invoke<BootstrapState>('add_copilot_account', { login });
}

export function linkDevinProfile(providerId?: string) {
  return invoke<BootstrapState | null>('link_devin_profile', { providerId: providerId ?? null });
}

export function removeLinkedAccount(providerId: string) {
  return invoke<BootstrapState>('remove_linked_account', { providerId });
}

export function launchClaudeProfile(id: string, open: boolean) {
  return invoke<string | null>('launch_claude_profile', { id, open });
}

export function claudeStatuslineSettings() {
  return invoke<string>('claude_statusline_settings');
}

export function linkLocalProfile(
  family: string,
  providerId: string | null,
  method: 'localProfile' | 'claudeSetup' | 'claudeCreate' | 'claudeLogin',
) {
  return invoke<BootstrapState | null>('link_local_profile', {
    family,
    providerId,
    ...(method === 'claudeSetup' ? { setup: 'chooseEmpty' } : {}),
    ...(method === 'claudeCreate' ? { setup: 'create' } : {}),
    ...(method === 'claudeLogin' ? { setup: 'signIn' } : {}),
  });
}

export function removeLocalProfile(providerId: string) {
  return invoke<BootstrapState>('remove_local_profile', { providerId });
}

export function saveOpenCodeWorkspace(key: string, providerId?: string, name?: string) {
  return invoke<BootstrapState>('add_opencode_workspace', { key, providerId, name });
}

export function signInOpenCode(providerId?: string) {
  return invoke<BootstrapState | null>('add_opencode_workspace', {
    key: null,
    providerId: providerId ?? null,
  });
}

export function saveKeyProfile(
  family: string,
  key: string,
  providerId: string | null,
  name?: string,
) {
  return invoke<BootstrapState>('save_key_profile', { family, providerId, key, name });
}

export function removeKeyProfile(providerId: string) {
  return invoke<BootstrapState>('remove_key_profile', { providerId });
}

export function removeCodexProfile(providerId: string) {
  return invoke<BootstrapState>('remove_codex_profile', { providerId });
}

export function refreshUsage(family?: string) {
  return family
    ? invoke<UsageViewState>('refresh_usage', { family })
    : invoke<UsageViewState>('refresh_usage');
}

export function refreshProviderUsage(providerId: string) {
  return invoke<UsageViewState>('refresh_provider_usage', { providerId });
}

export function profileActivity(providerId: string, refreshedAt: string, summary?: boolean) {
  return invoke<ProfileActivity>('codex_profile_activity', { providerId, refreshedAt, summary });
}

export function activityBreakdown(
  providerId: string,
  refreshedAt: string,
  kind: 'models' | 'credits',
  summary?: boolean,
) {
  return invoke<ActivityBreakdown>('codex_profile_activity', {
    providerId,
    refreshedAt,
    kind,
    summary,
  });
}

export function claimCodexResetCredit(
  { providerId, refreshedAt }: ResetTarget,
  expiresAt: string,
  redeemRequestId: string,
) {
  return invoke<ResetClaimOutcome>('claim_codex_reset_credit', {
    request: { providerId, refreshedAt, expiresAt, redeemRequestId },
  });
}

export function openProviderLink(providerId: string, linkIndex: number) {
  return invoke<void>('open_provider_link', { providerId, linkIndex });
}

export function getProviderApiKeyState(providerId: string) {
  return invoke<ProviderApiKeyState | null>('get_provider_api_key_state', { providerId });
}

export function saveProviderApiKey(providerId: string, apiKey: string) {
  return invoke<ApiKeyMutationOutcome>('save_provider_api_key', { providerId, apiKey });
}

export function deleteProviderApiKey(providerId: string) {
  return invoke<ApiKeyMutationOutcome>('delete_provider_api_key', { providerId });
}

export function getAppSettings() {
  return invoke<SettingsViewState>('get_app_settings');
}

export function saveAppSettings(
  settings: AppSettings,
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
  launchAtLoginChanged: boolean,
) {
  return invoke<SettingsViewState>('save_app_settings', {
    settings,
    expectedSettingsRevision,
    expectedAccountRevision,
    launchAtLoginChanged,
  });
}

export function resetCustomization(
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('reset_customization', {
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function resetAllSettings(
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('reset_all_settings', {
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function resetProviderCustomization(
  providerId: string,
  expectedSettingsRevision: number,
  expectedAccountRevision: number,
) {
  return invoke<SettingsViewState>('reset_provider_customization', {
    providerId,
    expectedSettingsRevision,
    expectedAccountRevision,
  });
}

export function requestNotificationPermission() {
  return invoke<SettingsViewState>('request_notification_permission');
}

export function openNotificationSettings() {
  return invoke<void>('open_notification_settings');
}

export function getLogPath() {
  return invoke<string>('get_log_path');
}

export function openLogFolder() {
  return invoke<void>('open_log_folder');
}

export function dismissMainWindow() {
  return invoke<void>('dismiss_main_window');
}

export function getPanelResizeEdge() {
  return invoke<PanelResizeEdge>('get_panel_resize_edge');
}

export function getPanelHeightMode() {
  return invoke<PanelHeightMode>('get_panel_height_mode');
}

export function fitPanelToContent(height: number) {
  return invoke<boolean>('fit_panel_to_content', { height });
}

export function setPanelHeightAutomatic() {
  return invoke<void>('set_panel_height_automatic');
}

export function setPanelHeightManual() {
  return invoke<void>('set_panel_height_manual');
}

export function beginPanelResize() {
  return invoke<PanelResizeEdge>('begin_panel_resize');
}

export function lockPanelResizeAxis() {
  return invoke<void>('lock_panel_resize_axis');
}

export function quitApplication() {
  return invoke<void>('quit_app');
}

export function checkForApplicationUpdates() {
  return invoke<UpdateStatus>('check_for_updates');
}

export function installApplicationUpdate() {
  return invoke<void>('install_update');
}

export function openUpdatePage() {
  return invoke<void>('open_update_page');
}

export function onUsageState(handler: PayloadHandler<UsageViewState>) {
  return onEvent('usage-state', handler);
}

export function onSettingsState(handler: PayloadHandler<SettingsViewState>) {
  return onEvent('settings-state', handler);
}

export function onOpenScreen(handler: PayloadHandler<string>) {
  return onEvent('open-screen', handler);
}

export function onMainWindowHidden(handler: PayloadHandler<void>) {
  return onEvent('main-window-hidden', handler);
}

export function onUpdateProgress(handler: PayloadHandler<UpdateProgress>) {
  return onEvent('update-progress', handler);
}
