// Adding to a file of lines. A crash or a full disk stops a writer in the middle of one. What the next writer puts right
// behind it is one unreadable line together with it: lost, although it was written.
import { fstatSync, readSync, writeSync } from "node:fs";

/** Whether the file ends in the middle of a line. `fd` is an append handle that may read too ("a+"). */
export function endsTorn(fd: number): boolean {
  const { size } = fstatSync(fd);
  const last = Buffer.alloc(1);
  return size > 0 && readSync(fd, last, 0, 1, size - 1) === 1 && last[0] !== 0x0a;
}

/** Adds one line in one write, so the lines of several writers never mix. A torn line before it stays a line of its own, as
 *  with `crates/plur1bus/src/audit.rs`. Throws when the disk took only a part: that is no line, and nobody may count on it. */
export function appendLine(fd: number, line: string): void {
  const bytes = Buffer.from(`${endsTorn(fd) ? "\n" : ""}${line}\n`, "utf8");
  if (writeSync(fd, bytes) !== bytes.length) throw new Error("the line could not be written whole");
}
