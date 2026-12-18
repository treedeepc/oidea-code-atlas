// Compile only the built-in authored curriculum, never imported material or AI output.
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { course } from "../web/atlas-lessons.js";

const {notes} = course("rust");
const examples = [...notes.values()].flatMap(({lesson}) => [lesson.sample,lesson.example]);
const modules = examples.map((code,i) => {
  if (!code.includes("fn main(")) throw Error("Missing entry " + i);
  return "mod lesson" + i + " { " + code.replace("fn main(","pub fn main(") + " }";
});
const calls = examples.map((_,i) => "lesson" + i + "::main();");
const dir = mkdtempSync(join(tmpdir(),"atlas-rust-lessons-"));
try {
  const exe = join(dir, process.platform === "win32" ? "examples.exe" : "examples");
  execFileSync("rustc",["--edition=2024","-","-o",exe],{input:modules.join("\n")+"\nfn main(){"+calls.join("\n")+"}"});
  execFileSync(exe,{timeout:15000});
  console.log("Compiled and ran " + examples.length + " built-in Rust programs.");
} finally {
  rmSync(dir,{recursive:true,force:true});
}
