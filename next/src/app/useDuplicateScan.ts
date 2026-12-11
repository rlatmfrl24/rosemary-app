import { useRef, useState } from "react";
import { errorText } from "../lib/library";
import {
	type DuplicateScanProgress,
	scanDuplicateHashes,
} from "../lib/quick-curation";

export function useDuplicateScan(onChanged: () => void) {
	const current = useRef(false);
	const [busy, setBusy] = useState(false);
	const [progress, setProgress] = useState<DuplicateScanProgress | null>(null);
	const [report, setReport] =
		useState<Awaited<ReturnType<typeof scanDuplicateHashes>>>();
	const [error, setError] = useState("");

	async function start() {
		if (current.current) return;
		current.current = true;
		setBusy(true);
		setProgress(null);
		setReport(undefined);
		setError("");
		try {
			const outcome = await scanDuplicateHashes((step) => {
				if (current.current) setProgress(step);
			});
			setReport(outcome);
			onChanged();
		} catch (error) {
			setError(errorText(error));
		} finally {
			current.current = false;
			setBusy(false);
		}
	}

	return { busy, error, progress, report, start };
}
