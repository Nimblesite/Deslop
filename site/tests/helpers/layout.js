import { expect } from "@playwright/test";

/** [SITE-LAYOUT] The page lays out inside its viewport: nothing scrolls sideways. */
export async function expectNoHorizontalOverflow(page) {
  const viewportWidth = await page.evaluate(() => document.documentElement.clientWidth);
  const bodyWidth = await page.evaluate(() => document.body.scrollWidth);
  expect(bodyWidth).toBeLessThanOrEqual(viewportWidth);
}
