export function renderBanner(lines: string[], width: number): string {
  const marker = "// drop";
  const padded = lines.map((line) => line.padEnd(width, " ").slice(0, width));
  const body = padded.filter((line) => !line.startsWith(marker)).join("\n");
  return `${marker}\n${body}\n`;
}
