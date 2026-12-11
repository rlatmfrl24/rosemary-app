import { getCurrentWindow } from "@tauri-apps/api/window";
import { useCallback, useEffect, useRef, useState } from "react";
import {
	beginIntakeWork,
	configureIntake,
	dispatchIntakeItem,
	INTAKE_PROGRESS_INTERVAL,
	type IntakeAction,
	type IntakeList,
	type IntakeSettings,
	type IntakeSettingsUpdate,
	type IntakeStatus,
	initialIntakeList,
	intakeProgressDelay,
	intakeStatus,
	intakeStep,
	prepareIntakeCollection,
	runIntakeCycle,
	runIntakeDispatch,
	stopIntakeWork,
} from "../lib/intake";
import { LatestRequest } from "../lib/latest-request";
import { displayPath, errorText } from "../lib/library";
import {
	reviewTagKey,
	setIntakeTagPreference,
	type TagPreference,
} from "../lib/review-tags";

const empty: IntakeSettings = {
	cursorUrl: "",
	downloadRoot: "",
	downloaderDir: "",
	preferred: [],
	excluded: [],
	autoStart: false,
};
const intakePhases: Record<IntakeAction, string> = {
	launch: "다운로더 실행 중",
	prepare: "다운로더 연결 확인 중",
	start: "수집 중",
	finish: "수집 마무리 중",
	crawl: "수집 중",
	dispatch: "전송 중",
	sync: "파일 대조 중",
};

type IntakePage = { list: IntakeList; offset: number };
const firstPage: IntakePage = { list: initialIntakeList, offset: 0 };
function matchesPage(status: IntakeStatus, page: IntakePage) {
	const lastPage =
		Math.floor(Math.max(0, status.counts[page.list] - 1) / 50) * 50;
	return (
		status.list === page.list &&
		status.offset === Math.min(page.offset, lastPage)
	);
}

export function useIntake({
	catalogReady,
	onChanged,
}: {
	catalogReady: boolean;
	onChanged: () => void;
}) {
	const [status, setStatus] = useState<IntakeStatus | null>(null);
	const [draft, setDraft] = useState<IntakeSettings>(empty);
	const [preferred, setPreferred] = useState("");
	const [excluded, setExcluded] = useState("");
	const [activity, setActivity] = useState<
		"idle" | "action" | "operation" | "cycle"
	>("idle");
	const busy = activity !== "idle";
	const [phase, setPhase] = useState("");
	const [downloaderLaunchComplete, setDownloaderLaunchComplete] =
		useState(false);
	const [error, setError] = useState("");
	const [progressError, setProgressError] = useState("");
	const [stopping, setStopping] = useState(false);
	const [confirmDownloader, setConfirmDownloader] = useState(false);
	const stop = useRef(false);
	const operation = useRef(0);
	const wake = useRef<(() => void) | null>(null);
	const running = useRef(false);
	const monitoringPaused = useRef(false);
	const refreshingDownloads = useRef<Promise<number | null> | null>(null);
	const queueRefresh = useRef(new LatestRequest());
	const page = useRef(firstPage);
	const loadPage = useCallback(
		() => intakeStatus(page.current.offset, page.current.list),
		[],
	);
	const ready = useRef<number | null>(null);
	const deletionStatus = useRef<{ revision: number; pending: boolean } | null>(
		null,
	);
	const previousCursor = useRef<string | null>(null);
	const alive = useRef(true);
	const onChange = useRef(onChanged);
	onChange.current = onChanged;
	const [fileKey, setFileKey] = useState("");
	const [filePath, setFilePath] = useState("");
	const publish = useCallback((s: IntakeStatus) => {
		const deletion = deletionStatus.current;
		if (
			!alive.current ||
			!matchesPage(s, page.current) ||
			(deletion && s.catalogRevision < deletion.revision)
		)
			return;
		queueRefresh.current.invalidate();
		const acknowledgesDeletion =
			deletion?.pending && s.catalogRevision === deletion.revision;
		const changedAfterDeletion =
			deletion?.pending && s.catalogRevision > deletion.revision;
		if (deletion) deletion.pending = false;
		setStatus(s);
		if (s.offset !== page.current.offset)
			page.current = { list: s.list, offset: s.offset };
		const before = previousCursor.current;
		setDraft((d) =>
			d.cursorUrl === before ? { ...d, cursorUrl: s.settings.cursorUrl } : d,
		);
		previousCursor.current = s.settings.cursorUrl;
		if (
			changedAfterDeletion ||
			(!acknowledgesDeletion &&
				ready.current !== null &&
				ready.current !== s.ready)
		)
			onChange.current();
		ready.current = s.ready;
	}, []);
	async function refreshAfterArchiveDeletion(revision: number) {
		if (revision > (deletionStatus.current?.revision ?? -1))
			deletionStatus.current = { revision, pending: true };
		try {
			publish(await loadPage());
		} catch (e) {
			if (alive.current) setError(errorText(e));
		}
	}
	const readCurrentPage = useCallback(
		async (s: IntakeStatus) => (matchesPage(s, page.current) ? s : loadPage()),
		[loadPage],
	);
	async function selectPage(list: IntakeList, offset = 0) {
		const next = { list, offset };
		page.current = next;
		queueRefresh.current.invalidate();
		try {
			const result = await intakeStatus(offset, list);
			if (page.current === next) publish(result);
		} catch (e) {
			if (alive.current && page.current === next) {
				page.current = status
					? { list: status.list, offset: status.offset }
					: firstPage;
				setError(errorText(e));
			}
		}
	}
	const refreshDownloads = useCallback(() => {
		if (monitoringPaused.current) return Promise.resolve(null);
		if (running.current) return Promise.resolve(INTAKE_PROGRESS_INTERVAL);
		if (refreshingDownloads.current) return refreshingDownloads.current;
		const refresh = (async () => {
			try {
				const id = await beginIntakeWork();
				if (monitoringPaused.current || !alive.current) return null;
				if (running.current) return INTAKE_PROGRESS_INTERVAL;
				const s = await readCurrentPage(await intakeStep("sync", id));
				if (alive.current && !monitoringPaused.current) {
					publish(s);
					setProgressError("");
				}
				return intakeProgressDelay(s);
			} catch (e) {
				if (alive.current && !monitoringPaused.current) {
					setProgressError(
						`다운로드 진행률을 갱신하지 못했습니다. ${errorText(e)}`,
					);
					try {
						const s = await loadPage();
						if (!monitoringPaused.current) publish(s);
					} catch {}
				}
				return 15000;
			} finally {
				refreshingDownloads.current = null;
			}
		})();
		refreshingDownloads.current = refresh;
		return refresh;
	}, [publish, readCurrentPage, loadPage]);
	const progressDelay = intakeProgressDelay(status);
	useEffect(() => {
		if (busy || progressDelay === null) return;
		let current = true;
		let timer = setTimeout(update, progressDelay);
		async function update() {
			const nextDelay = await refreshDownloads();
			if (current && nextDelay !== null) timer = setTimeout(update, nextDelay);
		}
		return () => {
			current = false;
			clearTimeout(timer);
		};
	}, [busy, progressDelay, refreshDownloads]);
	const edit = useCallback((s: IntakeSettings) => {
		setDraft({
			...s,
			downloadRoot: displayPath(s.downloadRoot),
			downloaderDir: displayPath(s.downloaderDir),
		});
		setPreferred(s.preferred.join("\n"));
		setExcluded(s.excluded.join("\n"));
	}, []);
	const action = useCallback(
		async (
			fn: () => Promise<void>,
			kind: "action" | "operation" | "cycle" = "action",
		) => {
			if (running.current) return;
			queueRefresh.current.invalidate();
			running.current = true;
			setActivity(kind);
			setError("");
			setDownloaderLaunchComplete(false);
			setStopping(false);
			stop.current = false;
			try {
				await refreshingDownloads.current;
				if (!stop.current || kind === "cycle") await fn();
			} catch (e) {
				if (alive.current && !stop.current) setError(errorText(e));
				try {
					publish(await loadPage());
				} catch {}
			} finally {
				running.current = false;
				if (alive.current) {
					setPhase("");
					setActivity("idle");
					setStopping(false);
				}
			}
		},
		[publish, loadPage],
	);
	const step = useCallback(
		async (next: IntakeAction) => {
			setPhase(intakePhases[next]);
			return readCurrentPage(await intakeStep(next, operation.current));
		},
		[readCurrentPage],
	);
	const run = useCallback(
		(
			work: () => Promise<void>,
			kind: "cycle" | "operation" = "operation",
			recordCycle = false,
		) =>
			action(async () => {
				if (!stop.current && (kind !== "cycle" || recordCycle))
					monitoringPaused.current = false;
				setProgressError("");
				operation.current = await beginIntakeWork(recordCycle);
				try {
					if (!stop.current) await work();
				} finally {
					operation.current = 0;
					if (kind === "cycle" && stop.current) {
						// Preserve a resumable cycle when the user stops during preparation.
						if (!recordCycle) await beginIntakeWork(true);
						publish(await loadPage());
					}
				}
			}, kind),
		[action, loadPage, publish],
	);
	const delay = useCallback(
		(ms: number) =>
			new Promise<void>((resolve) => {
				const finish = () => {
					clearTimeout(timer);
					wake.current = null;
					resolve();
				};
				const timer = setTimeout(finish, ms);
				wake.current = finish;
			}),
		[],
	);
	function requestStop() {
		stop.current = true;
		monitoringPaused.current = true;
		setStopping(true);
		wake.current?.();
		const id = operation.current;
		if (id) {
			void stopIntakeWork(id).catch((error) => {
				if (alive.current && operation.current === id)
					setError(errorText(error));
			});
		}
	}
	const cycle = useCallback(
		async (allowLaunch: boolean) => {
			const launchRequired = Symbol();
			await run(
				async () => {
					try {
						await runIntakeCycle(
							async (next) => {
								if (next !== "prepare") return step(next);
								setPhase(intakePhases.prepare);
								const prepared = await prepareIntakeCollection(
									operation.current,
									allowLaunch,
								);
								if (prepared === null) throw launchRequired;
								if (!stop.current) monitoringPaused.current = false;
								return readCurrentPage(prepared);
							},
							() => stop.current,
							publish,
							delay,
						);
						if (!stop.current) publish(await step("finish"));
					} catch (error) {
						if (error !== launchRequired) throw error;
						if (alive.current && !stop.current) setConfirmDownloader(true);
					}
				},
				"cycle",
				allowLaunch,
			);
		},
		[delay, publish, readCurrentPage, run, step],
	);
	async function launchDownloader() {
		await run(async () => {
			publish(await step("launch"));
			if (alive.current && !stop.current) setDownloaderLaunchComplete(true);
		});
	}
	async function dispatchAll() {
		await run(async () => {
			const latest = await loadPage();
			publish(latest);
			if (latest.pending === 0) return;
			const sent = await runIntakeDispatch(
				step,
				latest,
				() => stop.current,
				publish,
			);
			if (!stop.current && sent.waiting > 0) publish(await step("sync"));
		});
	}
	async function dispatchItem(key: string) {
		await run(async () => {
			publish(await step("prepare"));
			if (stop.current) return;
			setPhase(intakePhases.dispatch);
			const sent = await readCurrentPage(
				await dispatchIntakeItem(key, operation.current),
			);
			publish(sent);
			if (!stop.current && sent.waiting > 0) publish(await step("sync"));
		});
	}
	async function reconcile() {
		await run(async () => publish(await step("sync")));
	}
	async function refreshQueue() {
		if (running.current || refreshingDownloads.current) return;
		await queueRefresh.current.run(
			() => loadPage(),
			(latest) => {
				if (!refreshingDownloads.current) publish(latest);
			},
			(error) => {
				if (alive.current && !refreshingDownloads.current)
					setError(errorText(error));
			},
		);
	}
	useEffect(() => {
		if (!catalogReady) return;
		alive.current = true;
		let current = true;
		void intakeStatus()
			.then(async (s) => {
				if (!current) return;
				setError("");
				publish(s);
				edit(s.settings);
				if (
					s.configured &&
					s.settings.autoStart &&
					(!import.meta.env.DEV || (await getCurrentWindow().isVisible())) &&
					current
				) {
					void cycle(true);
				}
			})
			.catch((e) => {
				if (current) setError(errorText(e));
			});
		return () => {
			current = false;
			alive.current = false;
			queueRefresh.current.invalidate();
			stop.current = true;
			wake.current?.();
		};
	}, [catalogReady, cycle, publish, edit]);
	function resetAfterRestore() {
		setConfirmDownloader(false);
		stop.current = true;
		monitoringPaused.current = true;
		queueRefresh.current.invalidate();
		page.current = firstPage;
		deletionStatus.current = null;
		ready.current = null;
		wake.current?.();
		setStatus(null);
		edit(empty);
		setFileKey("");
		setFilePath("");
		setError("");
		setDownloaderLaunchComplete(false);
		setProgressError("");
	}
	const lines = (s: string) =>
		s
			.split(/\r?\n/)
			.map((s) => s.trim())
			.filter(Boolean);
	async function saveSettings(section: IntakeSettingsUpdate["section"]) {
		const update: IntakeSettingsUpdate =
			section === "paths"
				? {
						section,
						downloadRoot: draft.downloadRoot,
						downloaderDir: draft.downloaderDir,
					}
				: {
						section,
						cursorUrl:
							draft.cursorUrl === previousCursor.current
								? undefined
								: draft.cursorUrl,
						preferred: lines(preferred),
						excluded: lines(excluded),
						autoStart: draft.autoStart,
					};
		await action(async () => {
			const saved = await readCurrentPage(await configureIntake(update));
			publish(saved);
			const settings = saved.settings;
			if (section === "paths") {
				setDraft((current) => ({
					...current,
					downloadRoot: displayPath(settings.downloadRoot),
					downloaderDir: displayPath(settings.downloaderDir),
				}));
			} else {
				setDraft((current) => ({
					...current,
					cursorUrl: settings.cursorUrl,
					autoStart: settings.autoStart,
				}));
				setPreferred(settings.preferred.join("\n"));
				setExcluded(settings.excluded.join("\n"));
			}
			onChange.current();
		});
	}
	async function saveTagPreference(tag: string, preference: TagPreference) {
		if (running.current)
			throw Error("수집 작업을 마친 뒤 태그를 지정해주세요.");
		const key = reviewTagKey(tag);
		let writeError: unknown;
		await action(async () => {
			const saved = await setIntakeTagPreference(tag, preference).catch(
				(error) => {
					writeError = error;
					throw error;
				},
			);
			const assign = (draft: string, enabled: boolean) => {
				const remaining = draft
					.split(/\r?\n/)
					.filter((value) => reviewTagKey(value) !== key)
					.join("\n");
				return enabled && remaining
					? `${remaining}\n${key}`
					: enabled
						? key
						: remaining;
			};
			setPreferred((d) => assign(d, saved.preferred.includes(key)));
			setExcluded((d) => assign(d, saved.excluded.includes(key)));
			setStatus((s) => s && { ...s, settings: saved });
			onChange.current();
			publish(await loadPage());
		});
		if (writeError !== undefined) throw writeError;
	}

	return {
		status,
		draft,
		setDraft,
		preferred,
		setPreferred,
		excluded,
		setExcluded,
		busy,
		phase,
		downloaderLaunchComplete,
		error,
		setError,
		stopping,
		canStop: activity === "cycle" || activity === "operation",
		requestStop,
		fileKey,
		setFileKey,
		filePath,
		setFilePath,
		publish,
		refreshAfterArchiveDeletion,
		selectPage,
		readCurrentPage,
		edit,
		action,
		cycle,
		confirmDownloader,
		setConfirmDownloader,
		launchDownloader,
		dispatchAll,
		dispatchItem,
		reconcile,
		refreshQueue,
		progressError,
		saveSettings,
		saveTagPreference,
		resetAfterRestore,
	};
}
