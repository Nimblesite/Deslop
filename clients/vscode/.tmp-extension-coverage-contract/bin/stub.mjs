import { appendFileSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

const [tool, ...args] = process.argv.slice(2);
const log = resolve(process.env.STUB_DIR, "calls.log");
appendFileSync(log, `${[tool, ...args].join(" ")}\n`);
if (tool === "npm" && args[0] === "run" && args[1] === "compile") {
  const compiles = readFileSync(log, "utf8")
    .split("\n")
    .filter((line) => line.startsWith("npm run compile")).length;
  if (compiles >= 2) process.exit(3);
}
process.exit(0);
