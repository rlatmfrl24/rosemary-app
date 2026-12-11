import { useRef, useState } from "react";
import { errorText } from "../lib/library";
import type { ArchiveDeletionReceipt } from "../lib/review";
import {
	applyStoredArchive,
	prepareStoredArchive,
	type StoredArchiveAction,
	type StoredConfirmation,
} from "../lib/stored-trash";

export function useStoredArchiveDialog(
	onApplied: (receipt: ArchiveDeletionReceipt) => void,
) {
	const [confirmation, setConfirmation] = useState<StoredConfirmation | null>(
		null,
	);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const pending = useRef(false);
	const opener = useRef<HTMLElement | null>(null);
	async function run(action: () => Promise<void>) {
		if (pending.current) return;
		pending.current = true;
		setBusy(true);
		setError("");
		try {
			await action();
		} catch (e) {
			setError(errorText(e));
		} finally {
			pending.current = false;
			setBusy(false);
		}
	}
	function request(fileId: string, action: StoredArchiveAction) {
		if (confirmation || pending.current) return;
		opener.current =
			document.activeElement instanceof HTMLElement
				? document.activeElement
				: null;
		void run(async () =>
			setConfirmation(await prepareStoredArchive(fileId, action)),
		);
	}
	function cancel() {
		if (pending.current) return;
		setConfirmation(null);
		setError("");
		requestAnimationFrame(() => {
			if (
				document.activeElement === document.body &&
				opener.current?.isConnected
			)
				opener.current.focus({ preventScroll: true });
		});
	}
	function confirm() {
		if (!confirmation) return;
		void run(async () => {
			const receipt = await applyStoredArchive(confirmation);
			setConfirmation(null);
			onApplied(receipt);
		});
	}
	return { confirmation, busy, error, request, cancel, confirm };
}
