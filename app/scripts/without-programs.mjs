// Starts a program that finds nothing in %ProgramFiles%, so also no Tailscale of whoever runs a test.
// Git Bash cannot do this: it gives Windows programs the real folder, whatever the script says.
//   node without-programs.mjs <empty folder> <program> [arguments]
import { spawn } from "node:child_process";
import { sep } from "node:path";

const [folder, program, ...args] = process.argv.slice(2);
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^program(files|w6432)/i.test(name)));
for (const name of ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432"]) env[name] = folder.replaceAll("/", sep);
const child = spawn(program, args, { stdio: "inherit", env, windowsHide: true });
child.on("error", (error) => {
  console.error(error.message);
  process.exitCode = 1;
});
child.on("exit", (code) => (process.exitCode = code ?? 1));
