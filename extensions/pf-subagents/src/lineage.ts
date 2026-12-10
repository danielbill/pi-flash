/**
 * Lineage index — one logical agent per child session file.
 *
 * A `childId` names ONE RUN. Every process restarts the numbering at `sub-1`
 * (inside a process it is monotonic — `SubagentManager.reserveSequence` seeds it
 * from the transcript), and a `resume` continues an ended run under a fresh id.
 * What stays the same across runs is the child session file, so that file is the
 * identity of the *agent*: its name, profile and model carry over to every later
 * run, and hosts (menu, `list`) show one row per agent whose state is the newest
 * run's.
 *
 * Two feeds, one index: `session_start` seeds it from the transcript (the same
 * pass as `scanSessionBranch`), then every dispatch of this process records into
 * it. Nothing is persisted — a reopened session rebuilds it from its own branch.
 */

import { resolve } from "node:path";

import type { StopReason } from "./types.ts";

/** Phase of an agent = phase of its newest run (same vocabulary as `DescriptorPhase`). */
export type LineagePhase = "provisioning" | "active" | "completed" | "interrupted" | "failed" | "unknown";

export interface Lineage {
	sessionFile: string;
	/** The name given at the first run that had one (spawn's `label`). */
	label?: string;
	profile?: string;
	model?: string;
	/** Every run of this agent, oldest first. */
	runs: string[];
	/** Stop reason of the newest run, once it settled. */
	stopReason?: StopReason;
	/** Recency rank: transcript order for seeded agents, then one per new run. */
	order: number;
}

/** Path identity of a session file (case-insensitive on Windows, like the resume guard). */
export function lineageKey(sessionFile: string): string {
	const abs = resolve(sessionFile);
	return process.platform === "win32" ? abs.toLowerCase() : abs;
}

/** Settled phase from a stop reason — the manager's `list()` normalisation. */
export function phaseOf(stopReason: StopReason | undefined): LineagePhase {
	switch (stopReason) {
		case undefined:
			return "unknown";
		case "completed":
			return "completed";
		case "aborted":
			return "interrupted";
		default:
			return "failed";
	}
}

export interface LineageRunInput {
	sessionFile: string;
	childId: string;
	label?: string;
	profile?: string;
	model?: string;
	/** The delegating session's file; a bound index ignores runs of other sessions. */
	parentId?: string;
}

export class LineageIndex {
	#map = new Map<string, Lineage>();
	#order = 0;
	#sessionFile: string | undefined;

	/** Session this index describes (`undefined` = unbound: accepts every run). */
	get sessionFile(): string | undefined {
		return this.#sessionFile;
	}

	/** Rebind to a session and drop the previous session's agents. */
	bind(sessionFile: string | undefined): void {
		this.#map.clear();
		this.#order = 0;
		this.#sessionFile = sessionFile;
	}

	get(sessionFile: string): Lineage | undefined {
		return this.#map.get(lineageKey(sessionFile));
	}

	/** Every agent of the bound session, newest first. */
	entries(): Lineage[] {
		return [...this.#map.values()].sort((a, b) => b.order - a.order);
	}

	/**
	 * A run started under `childId`: the agent becomes the newest and is in
	 * flight again. `undefined` when the run belongs to another session (a bound
	 * index only tracks its own) — the caller then keeps its own books.
	 */
	record(input: LineageRunInput): Lineage | undefined {
		const mine =
			input.parentId === undefined || this.#sessionFile === undefined || input.parentId === this.#sessionFile;
		const key = lineageKey(input.sessionFile);
		const lineage = this.#map.get(key);
		if (!mine) return lineage;
		this.#order += 1;
		if (lineage) {
			if (!lineage.runs.includes(input.childId)) lineage.runs.push(input.childId);
			lineage.label ??= input.label;
			lineage.profile ??= input.profile;
			lineage.model ??= input.model;
			// The newest run decides the agent's state until it settles.
			delete lineage.stopReason;
			lineage.order = this.#order;
			return lineage;
		}
		const created: Lineage = {
			sessionFile: input.sessionFile,
			label: input.label,
			profile: input.profile,
			model: input.model,
			runs: [input.childId],
			order: this.#order,
		};
		this.#map.set(key, created);
		return created;
	}

	/**
	 * A run settled. Only the newest run's terminal state becomes the agent's:
	 * a late notice for an older run (its interrupt unwinding after a resume)
	 * must not settle the run that replaced it.
	 */
	settle(childId: string, sessionFile: string | undefined, stopReason: StopReason): void {
		if (!sessionFile) return;
		let lineage = this.get(sessionFile);
		if (!lineage) {
			// Terminal record of a run whose ack carried no file: still an agent.
			lineage = this.record({ sessionFile, childId });
		}
		if (!lineage || lineage.runs[lineage.runs.length - 1] !== childId) return;
		lineage.stopReason = stopReason;
	}
}
