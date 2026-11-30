/** Tokens the theme engine reads at start-up. */
export interface ThemeVars {
  name: string;
  mode: string;
  gapXs: number;
  gapSm: number;
  gapMd: number;
  gapLg: number;
  gapXl: number;
  radiusSm: number;
  radiusMd: number;
  dark: boolean;
  font: string;
  base: string;
}
