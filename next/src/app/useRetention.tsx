import { useEffect, useRef, useState } from "react";
import { displayPath, errorText } from "../lib/library";
import {
	loadReviewSetup,
	prepareArtistRetention,
	prepareRemainingRetention,
	prepareRetention,
	type RetentionBatch,
	type ReviewSetup,
	retentionStatus,
} from "../lib/review";

export function useRetention({
	revision,
	active,
	onApplied,
}: {
	revision: number;
	active: boolean;
	onApplied: () => void;
}) {
	const [setup, setSetup] = useState<ReviewSetup | null>(null);
	const [draft, setDraft] = useState("");
	const [dirty, setDirty] = useState(false);
	const [batch, setBatch] = useState<RetentionBatch | null>(null);
	const [busy, setBusy] = useState(false);
	const running = useRef(false);
	const [dialogOpen, setDialogVisible] = useState(false);
	const dialogOpenRef = useRef(false);
	function setDialogOpen(open: boolean) {
		dialogOpenRef.current = open;
		setDialogVisible(open);
	}
	const [reviewPlan, setReviewPlan] = useState<"remaining" | "artist" | null>(
		null,
	);
	const [error, setError] = useState("");
	const [excluded, setExcluded] = useState<Set<string>>(() => new Set());
	const draftDirty = useRef(false);
	const sequence = useRef(0);
	const latestRevision = useRef(revision);
	const prepareButton = useRef<HTMLButtonElement>(null);
	const summary = useRef<HTMLHeadingElement>(null);
	latestRevision.current = revision;
	const [opened, setOpened] = useState(false);
	const loadSetup = active || opened;
	useEffect(() => {
		if (!loadSetup) return;
		setOpened(true);
		const ticket = ++sequence.current;
		const requestedRevision = revision;
		void loadReviewSetup()
			.then((s) => {
				if (
					ticket !== sequence.current ||
					requestedRevision !== latestRevision.current
				)
					return;
				setSetup(s);
				if (!draftDirty.current) setDraft(displayPath(s.storage.path ?? ""));
			})
			.catch((e) => {
				if (ticket === sequence.current) setError(errorText(e));
			});
		return () => {
			sequence.current++;
		};
	}, [loadSetup, revision]);
	async function run(action: () => Promise<void>) {
		if (running.current) return;
		running.current = true;
		setBusy(true);
		setError("");
		try {
			await action();
		} catch (e) {
			setError(errorText(e));
		} finally {
			running.current = false;
			setBusy(false);
		}
	}
	async function configured(value: { path: string | null } | null) {
		if (!value) return;
		draftDirty.current = false;
		setDirty(false);
		setDraft(displayPath(value.path ?? ""));
		setBatch(null);
		setSetup(await loadReviewSetup());
	}
	function showReviewPlan(
		selection:
			| { fileId: string }
			| {
					revision: number;
					hiddenFileIds: readonly string[];
					displayedFileIds: readonly string[];
			  },
	) {
		if (running.current) return;
		setBatch(null);
		setReviewPlan("fileId" in selection ? "artist" : "remaining");
		setDialogOpen(true);
		void run(async () => {
			const current = await loadReviewSetup();
			setSetup(current);
			if (!current.storage.path || !dialogOpenRef.current) return;
			const plan =
				"fileId" in selection
					? await prepareArtistRetention(selection.fileId)
					: await prepareRemainingRetention(
							selection.revision,
							selection.hiddenFileIds,
							selection.displayedFileIds,
						);
			if (dialogOpenRef.current) setBatch(plan);
		});
	}
	async function revisit(id: string) {
		setBatch(null);
		const previous = await retentionStatus(id);
		if (previous.state !== "prepared") {
			setBatch(previous);
			return;
		}
		const current = await loadReviewSetup();
		setSetup(current);
		const eligible = new Set(
			current.queue
				.filter((r) => r.decision === "keep" && !excluded.has(r.fileId))
				.map((r) => r.fileId),
		);
		setBatch(
			await prepareRetention(
				previous.items
					.filter((i) => eligible.has(i.fileId))
					.map((i) => i.fileId),
			),
		);
	}
	const keep = setup?.queue.filter((r) => r.decision === "keep") ?? [];
	const candidates = keep.slice(0, 200);
	const selected = candidates.filter((r) => !excluded.has(r.fileId));
	function exclude(fileId: string) {
		setExcluded((old) => new Set([...old, fileId]));
		setBatch(null);
		prepareButton.current?.focus();
	}
	return {
		onApplied,
		setup,
		setSetup,
		draft,
		setDraft,
		dirty,
		setDirty,
		batch,
		setBatch,
		busy,
		dialogOpen,
		dialogOpenRef,
		setDialogOpen,
		reviewPlan,
		setReviewPlan,
		showReviewPlan,
		error,
		excluded,
		setExcluded,
		draftDirty,
		prepareButton,
		summary,
		keep,
		candidates,
		selected,
		run,
		configured,
		exclude,
		revisit,
	};
}
