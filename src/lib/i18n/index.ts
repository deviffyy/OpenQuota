import { getContext, setContext } from 'svelte';
import type { Language } from '../types';
import { tr } from './tr';
import { zhCN } from './zh-CN';

export type Message = keyof typeof tr;
export type Translate = (key: Message, values?: Record<string, string | number>) => string;
const translations = { tr, 'zh-CN': zhCN };
const context = Symbol('translations');

export function translator(language: () => Language | undefined): Translate {
  return (key, values) => {
    const locale = language();
    const text = locale && locale !== 'en' ? (translations[locale]?.[key] ?? key) : key;
    if (!values) return text;
    return text.replace(/\{(\w+)\}/g, (match, name) => String(values[name] ?? match));
  };
}

export const english = translator(() => 'en');

export function provideTranslations(language: () => Language | undefined) {
  return setContext(context, translator(language));
}

export function useTranslations() {
  return getContext<Translate | undefined>(context) ?? english;
}
