import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";
import { describe, expect, it } from "vitest";

/**
 * `app/ipc/commands.ts` is the only typed list of commands the webview can
 * call, and it is written by hand. These tests hold it to the Rust side's own
 * list, so a command added, removed or renamed on one side alone fails here
 * rather than as "command not found" (or a dead entry) at runtime.
 */

const root = fileURLToPath(new URL("..", import.meta.url));
const read = (path: string) => readFileSync(join(root, path), "utf8");

/** The keys of `interface Commands`, read with the TypeScript parser. */
function mappedCommands(): string[] {
  const file = ts.createSourceFile("commands.ts", read("app/ipc/commands.ts"), ts.ScriptTarget.Latest);
  const commands = file.statements.find(
    (node): node is ts.InterfaceDeclaration => ts.isInterfaceDeclaration(node) && node.name.text === "Commands",
  );
  if (!commands) throw new Error("app/ipc/commands.ts has no `interface Commands`");
  return commands.members.map((member) => {
    if (!member.name || !ts.isIdentifier(member.name)) throw new Error("every Commands key is a plain name");
    return member.name.text;
  });
}

/** The function names `tauri::generate_handler![...]` registers in `lib.rs`. */
function registeredCommands(): string[] {
  const lib = read("src-tauri/src/lib.rs");
  const body = /tauri::generate_handler!\[([^\]]*)\]/.exec(lib)?.[1];
  if (body === undefined) throw new Error("src-tauri/src/lib.rs has no generate_handler!");
  return body
    .split(",")
    .map((path) => path.trim())
    .filter((path) => path !== "")
    .map((path) => path.split("::").at(-1) ?? path);
}

function rustFiles(dir: string): string[] {
  return readdirSync(join(root, dir)).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(join(root, path)).isDirectory()) return rustFiles(path);
    return name.endsWith(".rs") ? [path] : [];
  });
}

/** Every function marked `#[tauri::command]` anywhere under `src-tauri/src`. */
function declaredCommands(): string[] {
  return rustFiles("src-tauri/src").flatMap((path) =>
    [...read(path).matchAll(/#\[tauri::command\]\s*pub(?:\(crate\))?\s+(?:async\s+)?fn\s+(\w+)/g)].map(
      (match) => match[1] ?? "",
    ),
  );
}

const sorted = (names: string[]) => names.toSorted();

describe("the typed command map", () => {
  it("names exactly the commands lib.rs registers", () => {
    expect(sorted(mappedCommands())).toEqual(sorted(registeredCommands()));
  });

  it("names each command once", () => {
    const names = mappedCommands();
    expect(new Set(names).size).toBe(names.length);
  });

  // A `#[tauri::command]` left out of `generate_handler!` compiles and is
  // simply not callable, so the handler list alone cannot be trusted as the
  // set of commands Rust defines.
  it("covers every #[tauri::command] in src-tauri/src", () => {
    expect(sorted(declaredCommands())).toEqual(sorted(registeredCommands()));
  });

  it("reads the lists it compares", () => {
    expect(registeredCommands()).toContain("open_project");
    expect(registeredCommands().length).toBeGreaterThan(50);
  });
});
