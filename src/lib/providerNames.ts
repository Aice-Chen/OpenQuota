import { isAccountProviderId } from './multiAccount';
import type { AppSettings } from './types';

export function canRenameProvider(providerId: string, renamableProviderIds: readonly string[]) {
  return renamableProviderIds.includes(providerId);
}

export function withProviderName(
  settings: AppSettings,
  providerId: string,
  value: string,
): AppSettings {
  const name = value.trim();
  const current = settings.providerNames[providerId]?.trim() ?? '';
  if (name === current) return settings;

  const providerNames = { ...settings.providerNames };
  if (name) providerNames[providerId] = name;
  else delete providerNames[providerId];
  return { ...settings, providerNames };
}

export function accountCustomName(settings: AppSettings, accountId: string): string {
  const explicit = settings.accountNames?.[accountId]?.trim();
  if (explicit) return explicit;
  if (isAccountProviderId(accountId)) {
    return settings.providerNames[accountId]?.trim() ?? '';
  }
  return '';
}

export function withAccountName(
  settings: AppSettings,
  accountId: string,
  value: string,
): AppSettings {
  const name = value.trim();
  const current = accountCustomName(settings, accountId);
  if (name === current) return settings;

  const accountNames = { ...(settings.accountNames ?? {}) };
  if (name) accountNames[accountId] = name;
  else delete accountNames[accountId];

  if (isAccountProviderId(accountId)) {
    const providerNames = { ...settings.providerNames };
    if (name) providerNames[accountId] = name;
    else delete providerNames[accountId];
    return { ...settings, accountNames, providerNames };
  }

  return { ...settings, accountNames };
}
