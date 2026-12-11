import { invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";
export interface IntakeSettings {
	cursorUrl: string;
	downloadRoot: string;
	downloaderDir: string;
	preferred: string[];
	excluded: string[];
	autoStart: boolean;
}
export type IntakeSettingsUpdate =
	| ({ section: "paths" } & Pick<
			IntakeSettings,
			"downloadRoot" | "downloaderDir"
	  >)
	| ({
			section: "conditions";
			cursorUrl?: string;
	  } & Pick<IntakeSettings, "preferred" | "excluded" | "autoStart">);
export interface IntakeRun {
	id: string;
	state: string;
	stopUrl: string;
	headUrl: string | null;
	nextCursor: string | null;
	pages: number;
	error: string | null;
}
export interface IntakeItem {
	sourceKey: string;
	gid: string;
	url: string;
	title: string;
	state: string;
	reason: string | null;
	priority: number;
	fileId: string | null;
	downloadPercent: number | null;
}
export const intakeLists = [
	"recentDownloads",
	"recentExcluded",
	"historyDownloads",
	"historyExcluded",
] as const;
export type IntakeList = (typeof intakeLists)[number];
export const initialIntakeList: IntakeList = "recentDownloads";
export interface IntakeStatus {
	list: IntakeList;
	counts: Record<IntakeList, number>;
	settings: IntakeSettings;
	configured: boolean;
	run: IntakeRun | null;
	resumePhase: "collection" | "downloads" | null;
	items: IntakeItem[];
	total: number;
	pending: number;
	waiting: number;
	activeDownloads: number;
	awaitingReceipt: boolean;
	outputNeeded: number;
	ready: number;
	catalogRevision: number;
	offset: number;
}
export function decodeSettings(x: unknown): IntakeSettings {
	const r = record(x);
	return {
		cursorUrl: str(r.cursorUrl),
		downloadRoot: str(r.downloadRoot),
		downloaderDir: str(r.downloaderDir),
		preferred: array(r.preferred).map(str),
		excluded: array(r.excluded).map(str),
		autoStart: bool(r.autoStart),
	};
}
const states = [
	"pending",
	"excluded",
	"existing",
	"conflict",
	"submitting",
	"unknown",
	"sent",
	"downloading",
	"engine_failed",
	"output_needed",
	"ready",
];
export function decodeIntake(x: unknown): IntakeStatus {
	const r = record(x);
	let run: IntakeRun | null = null;
	if (r.run !== null) {
		const v = record(r.run);
		const state = str(v.state);
		if (!["collecting", "complete", "blocked", "stopped"].includes(state))
			throw Error("수집 상태를 확인할 수 없습니다.");
		run = {
			id: str(v.id),
			state,
			stopUrl: str(v.stopUrl),
			headUrl: nullable(v.headUrl),
			nextCursor: nullable(v.nextCursor),
			pages: num(v.pages),
			error: nullable(v.error),
		};
	}
	const items = array(r.items).map((x) => {
		const v = record(x);
		const state = str(v.state);
		const fileId = nullable(v.fileId);
		if (!states.includes(state) || (state === "ready" && !fileId))
			throw Error("전송 상태를 확인할 수 없습니다.");
		const downloadPercent =
			v.downloadPercent === null ? null : num(v.downloadPercent);
		if (downloadPercent !== null && downloadPercent > 100)
			throw Error("다운로드 진행률 응답이 올바르지 않습니다.");
		return {
			sourceKey: str(v.sourceKey),
			gid: str(v.gid),
			url: str(v.url),
			title: str(v.title),
			state,
			reason: nullable(v.reason),
			priority: num(v.priority),
			fileId,
			downloadPercent,
		};
	});
	const list = intakeLists.find((value) => value === r.list);
	if (!list) throw Error("수집 목록 구분을 확인할 수 없습니다.");
	const resumePhase = r.resumePhase;
	if (
		resumePhase !== null &&
		resumePhase !== "collection" &&
		resumePhase !== "downloads"
	)
		throw Error("이어서 진행할 수집 단계를 확인할 수 없습니다.");
	const counts = record(r.counts);
	const s: IntakeStatus = {
		list,
		counts: {
			recentDownloads: num(counts.recentDownloads),
			recentExcluded: num(counts.recentExcluded),
			historyDownloads: num(counts.historyDownloads),
			historyExcluded: num(counts.historyExcluded),
		},
		settings: decodeSettings(r.settings),
		configured: bool(r.configured),
		run,
		resumePhase,
		items,
		total: num(r.total),
		pending: num(r.pending),
		waiting: num(r.waiting),
		activeDownloads: num(r.activeDownloads),
		awaitingReceipt: bool(r.awaitingReceipt),
		outputNeeded: num(r.outputNeeded),
		ready: num(r.ready),
		catalogRevision: num(r.catalogRevision),
		offset: num(r.offset),
	};
	if (
		s.items.length > 50 ||
		s.items.length > s.counts[list] ||
		Object.values(s.counts).reduce((sum, n) => sum + n, 0) !== s.total ||
		s.pending + s.waiting + s.ready > s.total ||
		s.activeDownloads + s.outputNeeded > s.waiting
	)
		throw Error("수집 개수 응답이 올바르지 않습니다.");
	return s;
}
export type IntakeAction =
	| "launch"
	| "prepare"
	| "start"
	| "finish"
	| "crawl"
	| "dispatch"
	| "sync";
export const INTAKE_PROGRESS_INTERVAL = 3000;
const receiptInterval = 10000;
export function intakeProgressDelay(s: IntakeStatus | null): number | null {
	if (!s?.activeDownloads) return s?.outputNeeded ? receiptInterval : null;
	return s.awaitingReceipt ? receiptInterval : INTAKE_PROGRESS_INTERVAL;
}

export const intakeStatus = async (
	offset = 0,
	list: IntakeList = initialIntakeList,
) => decodeIntake(await invoke("intake_status", { offset, list }));
export const dismissIntake = async (
	key: string,
	offset: number,
	list: IntakeList,
) => decodeIntake(await invoke("intake_dismiss", { key, offset, list }));
export const configureIntake = async (update: IntakeSettingsUpdate) =>
	decodeIntake(await invoke("intake_configure", { update }));
export const downloadSoundEnabled = async () =>
	bool(await invoke("intake_download_sound"));
export const setDownloadSoundEnabled = async (enabled: boolean) =>
	bool(await invoke("intake_download_sound", { enabled }));
export interface DownloadSoundOptions {
	sound: "system" | "bell" | "chime";
	volume: number;
}
function decodeDownloadSoundOptions(x: unknown): DownloadSoundOptions {
	const r = record(x);
	const sound = str(r.sound);
	const volume = num(r.volume);
	if (
		(sound !== "system" && sound !== "bell" && sound !== "chime") ||
		volume > 100
	)
		throw Error("다운로드 알림음 설정을 확인하지 못했습니다.");
	return { sound, volume };
}
export const downloadSoundOptions = async () =>
	decodeDownloadSoundOptions(await invoke("intake_download_sound_options"));
export const setDownloadSoundOptions = async (options: DownloadSoundOptions) =>
	decodeDownloadSoundOptions(
		await invoke("intake_download_sound_options", { options }),
	);
export const previewDownloadSound = (options: DownloadSoundOptions) =>
	invoke<void>("intake_preview_download_sound", { options });
export const beginIntakeWork = async (cycle = false) =>
	num(await invoke("intake_begin_work", { cycle }));
export const stopIntakeWork = (operation: number) =>
	invoke("intake_stop_work", { operation });
export async function prepareIntakeCollection(
	operation: number,
	allowLaunch: boolean,
) {
	const result = await invoke("intake_prepare_collection", {
		operation,
		allowLaunch,
	});
	return result === null ? null : decodeIntake(result);
}
export const intakeStep = async (action: IntakeAction, operation: number) =>
	decodeIntake(await invoke("intake_step", { action, operation }));
export const connectIntake = async (key: string, path: string) =>
	decodeIntake(await invoke("intake_connect", { key, path }));
export const chooseIntakePath = async (archive = false) =>
	nullable(await invoke("intake_choose_path", { archive }));
export async function runIntakeDispatch(
	step: (action: IntakeAction) => Promise<IntakeStatus>,
	status: IntakeStatus,
	stopped: () => boolean,
	publish: (s: IntakeStatus) => void,
) {
	if (stopped() || status.pending === 0) return status;
	let s = await step("prepare");
	publish(s);
	while (!stopped() && s.pending > 0) {
		const next = await step("dispatch");
		publish(next);
		if (!stopped() && next.pending >= s.pending)
			throw Error("전송 대기열이 변경되었습니다. 대기작을 다시 확인해주세요.");
		s = next;
	}
	return s;
}

export async function runIntakeCycle(
	step: (action: IntakeAction) => Promise<IntakeStatus>,
	stopped: () => boolean,
	publish: (s: IntakeStatus) => void,
	delay: (ms: number) => Promise<void>,
) {
	if (stopped()) return;
	let s = await step("prepare");
	publish(s);
	if (stopped()) return;
	if (s.resumePhase !== "downloads") {
		s = await step("start");
		publish(s);
	}
	while (!stopped() && s.run?.state === "collecting") {
		s = await step("crawl");
		publish(s);
		if (!stopped() && s.run?.state === "collecting") await delay(3000);
	}
	if (stopped()) return;
	if (s.run?.state !== "complete")
		throw Error(s.run?.error ?? "수집이 완료되지 않았습니다.");
	s = await runIntakeDispatch(step, s, stopped, publish);
	if (stopped() || s.waiting === 0) return;
	do {
		s = await step("sync");
		publish(s);
		if (stopped() || s.activeDownloads === 0) return;
		await delay(receiptInterval);
	} while (!stopped());
}

export const dispatchIntakeItem = async (key: string, operation: number) =>
	decodeIntake(await invoke("intake_dispatch_item", { key, operation }));
