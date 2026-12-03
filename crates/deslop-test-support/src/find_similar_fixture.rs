//! C# source shared by the live and MCP `find-similar` existing-code tests.

/// The workspace file holding the one method that initially exists once.
pub const LEDGER_FILE: &str = "Ledger.cs";

/// A workspace file whose `Settle` method exists nowhere else initially.
pub const LEDGER_SOURCE: &str = "namespace Books\n{\n    public static class Ledger\n    {\n        \
public static int Settle(int[] entries, int opening)\n        {\n            var balance = opening;\n            \
foreach (var entry in entries)\n            {\n                if (entry < 0)\n                {\n                    \
balance = balance + entry * 2;\n                }\n                else\n                {\n                    \
balance = balance + entry;\n                }\n            }\n            return balance;\n        }\n    }\n}\n";

/// What an agent is about to write: `Settle`, copied into a new class.
pub const COPY_OF_SETTLE: &str = "class Draft\n{\n    public static int Settle(int[] entries, int opening)\n    {\n        \
var balance = opening;\n        foreach (var entry in entries)\n        {\n            if (entry < 0)\n            {\n                \
balance = balance + entry * 2;\n            }\n            else\n            {\n                balance = balance + entry;\n            }\n        }\n        \
return balance;\n    }\n}\n";
