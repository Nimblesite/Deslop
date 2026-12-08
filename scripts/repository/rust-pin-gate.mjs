#!/usr/bin/env node
// [DEPLOY-RUST-PIN] One exact Rust toolchain everywhere: rust-toolchain.toml
// names it, and Cargo.toml's rust-version, every workflow's
// dtolnay/rust-toolchain step and the devcontainer's Rust feature must name
// the same full version. A floating or partial pin fails the lint.
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = new URL("../..", import.meta.url).pathname;
const read = (path) => readFileSync(join(root, path), "utf8");
const quotedValue = (text, key) =>
  [...text.matchAll(new RegExp(`^\\s*${key}\\s*[=:]\\s*"([^"]*)"`, "gm"))].map((match) => match[1]);

const [pinned] = quotedValue(read("rust-toolchain.toml"), "channel");
const failures = [];
const expect = (where, found) => {
  if (found !== pinned) failures.push(`${where}: "${found}" (expected "${pinned}")`);
};

if (!/^\d+\.\d+\.\d+$/.test(pinned ?? "")) failures.push(`rust-toolchain.toml: channel "${pinned}" is not an exact version`);
quotedValue(read("Cargo.toml"), "rust-version").forEach((found) => expect("Cargo.toml rust-version", found));

// Every workspace member must inherit `rust-version.workspace = true` except
// `crates/deslop-index`, which omits it solely so Kani 0.68.0 (bundled
// `rustc 1.100.0-nightly`) can formally verify the pure-Rust kernel crate.
const KANI_RUST_VERSION_EXEMPT = new Set(["crates/deslop-index"]);
const memberMatches = [...read("Cargo.toml").matchAll(/"(crates\/[^"]+)"/g)].map((m) => m[1]);
for (const member of memberMatches) {
  const manifest = read(join(member, "Cargo.toml"));
  const inherits = /^\s*rust-version\.workspace\s*=\s*true\s*$/m.test(manifest);
  if (KANI_RUST_VERSION_EXEMPT.has(member)) {
    if (inherits) failures.push(`${member}/Cargo.toml: listed as Kani rust-version exemption but sets rust-version.workspace = true`);
  } else if (!inherits) {
    failures.push(`${member}/Cargo.toml: missing rust-version.workspace = true`);
  }
}

const workflows = join(".github", "workflows");
readdirSync(join(root, workflows)).filter((name) => name.endsWith(".yml")).forEach((name) => {
  const lines = read(join(workflows, name)).split("\n");
  lines.forEach((line, index) => {
    if (!line.includes("dtolnay/rust-toolchain")) return;
    const input = lines.slice(index + 1, index + 4).find((next) => /^\s*toolchain:/.test(next));
    expect(`${workflows}/${name}:${index + 1}`, input?.split(":")[1].trim().replaceAll('"', ""));
  });
});

const devcontainer = JSON.parse(read(join(".devcontainer", "devcontainer.json")));
const rustFeature = Object.entries(devcontainer.features ?? {}).find(([id]) => id.includes("/features/rust:"));
expect(".devcontainer rust feature", rustFeature?.[1]?.version);

if (failures.length > 0) {
  console.error(`Rust toolchain pin drift (every pin must be ${pinned}):\n  ${failures.join("\n  ")}`);
  process.exit(1);
}
console.log(`==> Rust pinned to ${pinned} everywhere`);
