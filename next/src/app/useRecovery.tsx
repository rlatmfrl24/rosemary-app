import { useEffect, useRef, useState } from "react";
import { displayPath, errorText } from "../lib/library";
import {
	createBackup,
	prepareRecovery,
	type RecoveryPage,
	type RecoverySummary,
	recoveryPage,
	recoverySetup,
} from "../lib/recovery";

export function useRecovery({
	revision,
	active,
	onApplied,
}: {
	revision: number;
	active: boolean;
	onApplied: () => Promise<void>;
}) {
	const [backup, setBackup] = useState("");
	const [roots, setRoots] = useState("");
	const [recent, setRecent] = useState<RecoverySummary[]>([]);
	const [page, setPage] = useState<RecoveryPage | null>(null);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const [message, setMessage] = useState("");
	const sequence = useRef(0);
	const latestRevision = useRef(revision);
	latestRevision.current = revision;
	const rootsDirty = useRef(false);
	const result = useRef<HTMLElement>(null);
	const [opened, setOpened] = useState(false);
	const loadSetup = active || opened;
	useEffect(() => {
		if (!loadSetup) return;
		setOpened(true);
		let active = true;
		void recoverySetup()
			.then((s) => {
				if (!active || revision !== latestRevision.current) return;
				setRecent(s.recent);
				if (!rootsDirty.current) setRoots(s.roots.map(displayPath).join("\n"));
			})
			.catch((e) => {
				if (active && revision === latestRevision.current)
					setError(errorText(e));
			});
		return () => {
			active = false;
		};
	}, [loadSetup, revision]);
	async function run(action: () => Promise<void>) {
		const ticket = ++sequence.current;
		setBusy(true);
		setError("");
		setMessage("");
		try {
			await action();
		} catch (e) {
			if (ticket === sequence.current) setError(errorText(e));
		} finally {
			if (ticket === sequence.current) setBusy(false);
		}
	}
	async function load(id: string, offset = 0) {
		setPage(await recoveryPage(id, offset));
		setTimeout(() => result.current?.focus(), 0);
	}
	async function prepare(current: boolean) {
		const path = current ? (await createBackup()).path : backup;
		setBackup(displayPath(path));
		const preview = await prepareRecovery(
			path,
			roots
				.split(/\r?\n/)
				.map((s) => s.trim())
				.filter(Boolean),
		);
		await load(preview.id);
		setRecent((await recoverySetup()).recent);
	}
	const summary = page?.summary;
	const applied = summary?.state === "applied";
	return {
		onApplied,
		backup,
		setBackup,
		roots,
		setRoots,
		recent,
		setRecent,
		page,
		setPage,
		busy,
		error,
		message,
		setMessage,
		rootsDirty,
		result,
		summary,
		applied,
		run,
		load,
		prepare,
	};
}
