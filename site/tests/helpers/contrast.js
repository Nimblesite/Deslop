// The WCAG relative-luminance and contrast-ratio arithmetic the issue pages
// are held to. Written out independently of the page's own ink chooser in
// site/src/assets/js/issues/dom.js on purpose: a test that imported the code
// it judges could only ever agree with it. It runs inside the page, so it is
// one self-contained function Playwright can serialise.

/** The lowest contrast ratio WCAG 2.1 calls readable for body text (AA). */
export const READABLE_CONTRAST = 4.5;

/** The contrast ratio of `locator`'s text against its effective background. */
export async function contrastRatio(locator) {
  return locator.evaluate((element) => {
    const luminance = (color) => {
      const values = color.match(/[\d.]+/g).slice(0, 3).map((value) => Number(value) / 255);
      const linear = values.map((value) => value <= 0.04045 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4);
      return 0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2];
    };
    const style = getComputedStyle(element);
    const foreground = luminance(style.color);
    const backgroundColor = style.backgroundColor === "rgba(0, 0, 0, 0)" ? getComputedStyle(element.parentElement).backgroundColor : style.backgroundColor;
    const background = luminance(backgroundColor);
    return (Math.max(foreground, background) + 0.05) / (Math.min(foreground, background) + 0.05);
  });
}
