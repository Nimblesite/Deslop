import { expect } from "@playwright/test";

/** Plays `video` muted — browsers refuse an audible autoplay — and waits until it is rolling. */
export async function playMuted(video) {
  await video.evaluate((element) => { element.muted = true; return element.play(); });
  await expect.poll(() => video.evaluate((element) => element.currentTime)).toBeGreaterThan(0);
}
