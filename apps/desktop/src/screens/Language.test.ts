// The device's language rarely matches a bundled tag verbatim: macOS reports
// `en-CN` for English on a China-configured machine, and `zh-Hans-CN` for
// Chinese. Without the fallback `t()` finds no table and the first draw shows
// raw keys (`nav.overview`) until the user picks a language by hand.

import { expect, test } from "nsh/test";
import { matchLocale } from "./Language";

test("a bundled tag is used as it is", () => {
  expect(matchLocale("en-US")).toBe(null);
  expect(matchLocale("zh-CN")).toBe(null);
});

test("a region variant falls back to its language", () => {
  // The case that left the first screen untranslated.
  expect(matchLocale("en-CN")).toBe("en-US");
  expect(matchLocale("en-GB")).toBe("en-US");
  expect(matchLocale("zh-TW")).toBe("zh-CN");
});

test("a script subtag falls back to its language", () => {
  expect(matchLocale("zh-Hans-CN")).toBe("zh-CN");
  expect(matchLocale("zh-Hant-TW")).toBe("zh-CN");
});

test("an unbundled language falls back to English", () => {
  expect(matchLocale("ja-JP")).toBe("en-US");
  expect(matchLocale("de-DE")).toBe("en-US");
});

test("an unknown tag falls back to English", () => {
  expect(matchLocale("")).toBe(null);
});
