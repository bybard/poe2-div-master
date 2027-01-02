import fs from "node:fs";

const version = (process.argv[2] || "").trim();
if (!version) {
  console.error("VERSION is required. Example: make release VERSION=0.1.1");
  process.exit(1);
}
if (/["\\\s]/.test(version)) {
  console.error(`VERSION ${version} is not valid for Cargo.toml or tauri.conf.json.`);
  process.exit(1);
}

function replaceFirst(path, pattern, replacement) {
  const text = fs.readFileSync(path, "utf8");
  if (!pattern.test(text)) {
    console.error(`Could not find version in ${path}`);
    process.exit(1);
  }
  pattern.lastIndex = 0;
  fs.writeFileSync(path, text.replace(pattern, replacement));
}

replaceFirst("src-tauri/Cargo.toml", /^version = "[^"]*"/m, `version = "${version}"`);
replaceFirst(
  "src-tauri/tauri.conf.json",
  /"version"\s*:\s*"[^"]*"/,
  `"version": "${version}"`,
);

console.log(
  `Wrote version ${version} into src-tauri/Cargo.toml and src-tauri/tauri.conf.json. These file changes are left uncommitted.`,
);
