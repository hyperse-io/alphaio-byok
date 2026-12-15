import { Image, Text, View } from "nsh";

// The Dock icon's mark without its tile: hexagon and A, so it can sit on any
// surface at small sizes. Kept as a data URI like `ui/icons.generated.ts` so
// the mark is colored once and shared by the app and its visual fixtures.
const BRAND_MARK = `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
  <defs>
    <linearGradient id="hex" x1="0.1" y1="0" x2="0.9" y2="1">
      <stop offset="0" stop-color="#5B8CFF"/>
      <stop offset="0.42" stop-color="#4F6BF5"/>
      <stop offset="1" stop-color="#8B5CF6"/>
    </linearGradient>
    <linearGradient id="rim" x1="0.2" y1="0" x2="0.8" y2="0.7">
      <stop offset="0" stop-color="#BFD4FF" stop-opacity="0.9"/>
      <stop offset="1" stop-color="#C4B5FD" stop-opacity="0.15"/>
    </linearGradient>
    <linearGradient id="letter" x1="0.3" y1="0" x2="0.7" y2="1">
      <stop offset="0" stop-color="#FFFFFF"/>
      <stop offset="1" stop-color="#E4E9FF"/>
    </linearGradient>
  </defs>
  <path d="M32 8 51.25 19v22L32 52 12.75 41V19Z" fill="url(#hex)"/>
  <path d="M32 8 51.25 19v22L32 52 12.75 41V19Z" fill="none" stroke="url(#rim)" stroke-width="0.7" stroke-linejoin="round"/>
  <path d="M32 12.5 45 21.25v17.5L32 47.5 19 38.75v-17.5Z" fill="#0E1124" fill-opacity="0.55"/>
  <path d="M32 17.75 42.5 44h-5.25l-2-5.25h-6.5l-2 5.25H21.5Z" fill="url(#letter)"/>
  <path d="M32 27.75 35 35.75 29 35.75Z" fill="#12142B"/>
  <circle cx="32" cy="18.5" r="1.5" fill="#C4B5FD"/>
</svg>`)}`;

export const BRAND_NAME = "AlphaIO";

/** The app's mark alone, for a bar or a header's trailing edge. */
export function BrandMark(props: { size?: number }) {
  const size = () => props.size ?? 20;
  return (
    <Image
      src={BRAND_MARK}
      fadeDuration={0}
      accessibilityElementsHidden
      importantForAccessibility="no"
      class="shrink-0"
      style={{ width: size(), height: size(), objectFit: "contain" }}
    />
  );
}

/** The mark and the product's name, as the window chrome leaves it implied. */
export function BrandLockup(props: { size?: number }) {
  return (
    <View class="flex-row items-center gap-2">
      <BrandMark size={props.size ?? 20} />
      <Text class="text-xs font-medium text-muted-foreground">{BRAND_NAME}</Text>
    </View>
  );
}
