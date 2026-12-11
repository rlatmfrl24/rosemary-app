import { invoke } from "@tauri-apps/api/core";
import { decodeSettings, type IntakeSettings } from "./intake.ts";

export type TagPreference = "preferred" | "excluded" | "neutral";

export function reviewTagKey(tag: string): string {
	// Use the same per-character lowercase mapping as the Rust tag policy.
	return Array.from(tag.normalize("NFKC"), (character) =>
		character.toLowerCase(),
	)
		.join("")
		.replace(/\p{White_Space}+/gu, " ")
		.split(":")
		.map((part) => part.replace(/^ | $/g, ""))
		.join(":");
}

export async function setIntakeTagPreference(
	tag: string,
	preference: TagPreference,
): Promise<IntakeSettings> {
	return decodeSettings(
		await invoke("reading_set_tag_preference", { tag, preference }),
	);
}
