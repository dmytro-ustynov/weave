import type { RetentionCategory, RetentionRules } from '../types';

export const retentionCategories: RetentionCategory[] = ['cookies', 'storage', 'cache', 'history'];

// Both editors send just changed fields. Omitting a category from the
// full JSON document restores its default without resetting its siblings.
export function retentionPatch(before: RetentionRules = {}, after: RetentionRules = {}) {
  const patch: RetentionRules = {};
  if (JSON.stringify(before.keepSites ?? []) !== JSON.stringify(after.keepSites ?? [])) {
    patch.keepSites = after.keepSites ?? [];
  }
  for (const key of retentionCategories) {
    const value = after.afterRun?.[key] ?? 'keep';
    if (value !== (before.afterRun?.[key] ?? 'keep')) {
      (patch.afterRun ??= {})[key] = value;
    }
  }
  return patch;
}

export function protects(host: string, sites: string[]) {
  return sites.some(site => host === site || host.endsWith('.' + site));
}
