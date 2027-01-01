/** Which mark (`StateIcon`) a known state has: one table a kind of thing, for every screen. */
import type { Group, TaskState } from "../constructs";
import type { CellState } from "../orchestra";
import type { StateName } from "../theme/icons";

/** A run's (`stateOf` in src/orchestra.ts). */
export const RUN_STATE: Record<CellState, StateName> = { run: "running", input: "input", failed: "failed", idle: "idle", unknown: "unknown" };
/** A bot's (`groupOf` in src/constructs.ts); one that asks is `input` whatever its group. */
export const BOT_STATE: Record<Group, StateName> = { active: "running", paused: "paused", failed: "failed", unknown: "unknown", stopped: "stopped" };
/** A task's. */
export const TASK_STATE: Record<TaskState, StateName> = {
  queued: "queued", starting: "running", running: "running", held: "input", waiting: "queued", paused: "paused",
  interrupted: "lost", done: "done", failed: "failed", cancelled: "stopped",
};
/** What is known of a server's link (`dotOf` in src/servers.ts); `warn`: only some of them answer. */
export type ServerLink = "ok" | "wait" | "warn" | "bad" | "off";
export const LINK_STATE: Record<ServerLink, StateName> = { ok: "linked", wait: "queued", warn: "warning", bad: "lost", off: "idle" };
