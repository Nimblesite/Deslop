// The two viewports every browser-driven surface is checked at: a desktop
// window and a phone. Named once so the webview and HTML-report suites
// measure the same layouts.

export interface ViewportCase {
  readonly name: string;
  readonly width: number;
  readonly height: number;
}

export const DESKTOP_VIEWPORT: ViewportCase = { name: "desktop", width: 1280, height: 900 };
export const NARROW_VIEWPORT: ViewportCase = { name: "narrow", width: 390, height: 844 };

export const VIEWPORTS: readonly ViewportCase[] = [DESKTOP_VIEWPORT, NARROW_VIEWPORT];
