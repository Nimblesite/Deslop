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
    const LINEAR_CUTOFF = 0.04045;
    const LINEAR_DIVISOR = 12.92;
    const GAMMA_OFFSET = 0.055;
    const GAMMA_DIVISOR = 1.055;
    const GAMMA_EXPONENT = 2.4;
    const WEIGHTS = [0.2126, 0.7152, 0.0722];
    const toLinear = (channel) =>
      channel <= LINEAR_CUTOFF ? channel / LINEAR_DIVISOR : ((channel + GAMMA_OFFSET) / GAMMA_DIVISOR) ** GAMMA_EXPONENT;
    const luminance = (color) =>
      color
        .match(/[\d.]+/g)
        .slice(0, 3)
        .reduce((sum, raw, index) => sum + WEIGHTS[index] * toLinear(Number(raw) / 255), 0);
    const style = getComputedStyle(element);
    const foreground = luminance(style.color);
    const backgroundColor = style.backgroundColor === "rgba(0, 0, 0, 0)" ? getComputedStyle(element.parentElement).backgroundColor : style.backgroundColor;
    const background = luminance(backgroundColor);
    return (Math.max(foreground, background) + 0.05) / (Math.min(foreground, background) + 0.05);
  });
}
