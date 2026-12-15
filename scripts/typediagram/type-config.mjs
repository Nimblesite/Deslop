import { CORE_TYPE_CONFIG } from "./type-config-core.mjs";
import { MCP_TYPE_CONFIG } from "./type-config-mcp.mjs";
import { REPORT_TYPE_CONFIG } from "./type-config-report.mjs";

export const TYPE_CONFIG = {
  ...CORE_TYPE_CONFIG,
  ...MCP_TYPE_CONFIG,
  ...REPORT_TYPE_CONFIG,
};
