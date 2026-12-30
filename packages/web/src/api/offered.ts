// What the pages have controls for and the server does not (yet) let a browser do. The Harness API answers such a call with `web-method`, whoever
// asks: packages/api/src/rpc-route.ts holds an explicit list, and an addition to it is a decision about what a browser may do. Until then the
// pages leave the control out or say that the part is not available here; a button that can only fail helps nobody.
// test/server-contract.test.ts compares both lists with the server's. A row that the server offers by now fails there; taking it out here brings
// the control back.
import { GALLERY_ENABLED } from "../nav.ts";

/** Methods of `POST /rpc`. */
export const NOT_OFFERED: readonly string[] = [
  // Setup: a backup from the browser. Backups run on the host (`plur1bus backup`).
  "admin.backup.snapshot",
  // Providers: handing over the address of a login by hand. No server has this method.
  "auth.login.callback",
  // Switchboard: comparing the keys of a Matrix device.
  "channel.crypto",
  // Recurring tasks: sending results into a channel.
  "delivery.target.add", "delivery.target.confirm", "delivery.target.list", "delivery.target.remove",
  // Dreams: reading the diary.
  "dreams.diary",
  // Users & roles: the channel accounts of the signed-in person.
  "identity.link.approve", "identity.link.decline", "identity.link.list", "identity.principals",
  // Memories: search with explanation, counts, change proposals.
  "memory.proposals.list", "memory.recall", "memory.state",
  // Models: looking for new ones, marking them as seen, trying one out.
  "models.acknowledge", "models.scan", "models.test",
  // Modules: starting, stopping and removing them.
  "module.restart", "module.start", "module.stop", "module.uninstall", "module.watch",
  // Projects: columns, assignees and the archive of the board.
  "project.card.archive", "project.card.assign", "project.card.unarchive", "project.card.unassign",
  "project.column.create", "project.column.delete", "project.column.move", "project.column.update",
  // Secrets: the description of one, and which agent uses which.
  "secret.describe", "secret.grants.list",
  // Voice: back to the profile of the installation.
  "voice.agent.override.clear",
];

/** Notifications that pages would refresh on and that `/events` does not forward (WEB_EVENT_NAMES in packages/api/src/events-route.ts). */
export const NOT_FORWARDED: readonly string[] = ["breakglass.notice", "media.job.finished", "media.job.progress", "memory.proposal", "models.changed", "module.state"];

/** Tests of a page part that waits for the server name what they need from it; the shipped bundle has no such switch. */
const beyond = (name: string): boolean => GALLERY_ENABLED && ((globalThis as { __beyond?: readonly string[] }).__beyond ?? []).includes(name);
export const offered = (method: string): boolean => !NOT_OFFERED.includes(method) || beyond(method);
export const forwarded = (event: string): boolean => !NOT_FORWARDED.includes(event) || beyond(event);
