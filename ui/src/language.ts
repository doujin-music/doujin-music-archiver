/** Prefer Japanese glyphs when kana identify the language of a title or name. */
export function textLanguage(text?: string | null): "ja" | undefined {
  return text && /[\p{Script=Hiragana}\p{Script=Katakana}]/u.test(text)
    ? "ja"
    : undefined;
}
