export const MCP_TYPE_CONFIG = {
  JsonRpcRequest: {
    // TODO(typeDiagram#27, #28): drop `skipTs` and the `String`
    // placeholder for `params` once typeDiagram supports per-target
    // gating and an `Any`/`Json` field type natively.
    docs: "JSON-RPC 2.0 incoming frame (request or notification). A frame without `id` is a notification ([MCP-JSONRPC]).",
    derives: ["Debug", "Clone", "Deserialize"],
    skipTs: true,
    fieldOverrides: {
      params: "Option<serde_json::Value>",
    },
    fieldSerdeAttrs: {
      params: ["default"],
      id: ["default"],
    },
    fieldDocs: {
      jsonrpc: "Must equal `JSONRPC_VERSION`.",
      method: "Method name, e.g. `\"tools/list\"`.",
      params: "Optional parameters payload.",
      id: "Request identifier. Absent for notifications.",
    },
  },
  JsonRpcError: {
    // TODO(typeDiagram#27, #28, #29): drop `skipTs`, the `String`
    // placeholder for `data`, and the raw `skip_serializing_if`
    // attribute once typeDiagram supports per-target gating, an
    // `Any`/`Json` field type, and an "omit-when-absent" optional
    // field type natively.
    docs: "JSON-RPC 2.0 error object ([MCP-JSONRPC]). `data` carries an arbitrary structured payload (tree-sitter error ranges, list of supported languages, ...).",
    derives: ["Debug", "Clone", "Serialize", "Deserialize"],
    skipTs: true,
    fieldOverrides: {
      code: "i32",
      data: "Option<serde_json::Value>",
    },
    fieldSerdeAttrs: {
      data: ['skip_serializing_if = "Option::is_none"'],
    },
    fieldDocs: {
      code: "Numeric error code — see `ErrorCode` for the canonical set.",
      message: "Short human-readable message.",
      data: "Optional structured payload; omitted from the wire when `None`.",
    },
  },
  ErrorCode: {
    // TODO(typeDiagram#25, #27, #30): drop `variantDiscriminants`,
    // `skipTs`, and the auto-injected `#[repr(i32)]` (in
    // `decorateItem`) once typeDiagram supports explicit numeric
    // discriminants, per-target gating, and `@repr(i32)` natively.
    docs: "Canonical JSON-RPC / MCP error codes ([MCP-JSONRPC]). `-32700..=-32600` are JSON-RPC 2.0 reserved; `-32000..=-32099` are reserved for server-defined errors and host MCP-specific codes.",
    derives: ["Debug", "Clone", "Copy"],
    skipTs: true,
    variantDiscriminants: {
      ParseError: "-32_700",
      InvalidRequest: "-32_600",
      MethodNotFound: "-32_601",
      InvalidParams: "-32_602",
      InternalError: "-32_603",
      UnparseableInput: "-32_001",
      UnsupportedLanguage: "-32_002",
      PathOutsideRoot: "-32_003",
      BackendError: "-32_004",
      AnalysisInProgress: "-32_005",
    },
    variantDocs: {
      ParseError: "Invalid JSON received by the server.",
      InvalidRequest: "The JSON sent is not a valid Request object.",
      MethodNotFound: "The method does not exist / is not available.",
      InvalidParams: "Invalid method parameter(s).",
      InternalError: "Internal JSON-RPC error.",
      UnparseableInput: "`find-similar` received a snippet tree-sitter could not parse ([MCP-TOOL-FINDSIMILAR]).",
      UnsupportedLanguage: "`find-similar` received a language id the session does not know ([MCP-TOOL-FINDSIMILAR]).",
      PathOutsideRoot: "Path argument resolved outside the workspace root ([MCP-SAFETY]).",
      BackendError: "Tool call failed at the `LiveApi` / session layer.",
      AnalysisInProgress: "The LSP is running its first analysis and has no completed report yet.",
    },
  },
  SchemaDocPayload: {
    docs: "Wire payload for the LSP `deslop/reportSchemaDoc` and MCP `report-schema-doc` lookups. Carries the markdown schema explanation that used to ride every `report-get` response (kept off the live wire by [LSP-WIRE-BUDGET]).",
    derives: ["Debug", "Clone", "Serialize", "Deserialize"],
    fieldDocs: {
      schema_doc: "Markdown body documenting the report JSON shape.",
    },
  },
  HiddenCountParams: {
    docs: "IPC parameters for `report/hiddenCount`: counts hidden clone clusters matching an MCP `duplicates`/`rescan` query ([MCP-TOOL-DUPLICATES]).",
    derives: ["Debug", "Clone", "Default", "Serialize", "Deserialize"],
    skipTs: true,
    fieldOverrides: {
      start_byte: "Option<usize>",
      end_byte: "Option<usize>",
    },
    fieldSerdeAttrs: {
      path: ["default", 'skip_serializing_if = "Option::is_none"'],
      start_byte: ["default", 'skip_serializing_if = "Option::is_none"'],
      end_byte: ["default", 'skip_serializing_if = "Option::is_none"'],
    },
    fieldDocs: {
      filters: "Active duplicate-cluster filters (effective kinds, language, severity, min size, path fragment).",
      path: "Optional workspace-relative file scope.",
      start_byte: "Optional inclusive start byte for a range scope.",
      end_byte: "Optional exclusive end byte for a range scope.",
    },
  },
  HiddenCountResult: {
    docs: "IPC result for `report/hiddenCount` ([MCP-TOOL-DUPLICATES]).",
    derives: ["Debug", "Clone", "Copy", "Serialize", "Deserialize"],
    skipTs: true,
    fieldOverrides: {
      clusters_hidden: "usize",
    },
    fieldDocs: {
      clusters_hidden: "Hidden clone clusters matching the requested filters and scope.",
    },
  },
};
