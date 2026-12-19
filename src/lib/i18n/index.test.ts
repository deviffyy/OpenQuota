import { describe, expect, it } from 'vitest';
import { english, translator } from './index';
import { tr } from './tr';
import { zhCN } from './zh-CN';

describe('interface translations', () => {
  it('keeps named placeholders in every translation', () => {
    const placeholders = (text: string) => (text.match(/\{\w+\}/g) ?? []).sort();
    for (const dictionary of [tr, zhCN]) {
      for (const [key, text] of Object.entries(dictionary)) {
        expect(text.trim().length).toBeGreaterThan(0);
        expect(placeholders(text), key).toEqual(placeholders(key));
      }
    }
  });

  it('keeps names literal even if they look like a message or a replacement', () => {
    const name = 'Settings {name} $&';
    expect(translator(() => 'tr')('Reset {name}', { name })).toBe(name + ' ayarlarını sıfırla');
    expect(translator(() => 'zh-CN')('Reset {name}', { name })).toBe('重置 ' + name);
    expect(english('Reset {name}', { name })).toBe('Reset ' + name);
    expect(translator(() => undefined)('Language')).toBe('Language');
  });
});
