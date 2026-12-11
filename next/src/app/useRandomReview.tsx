import {
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { errorText, openFile } from "../lib/library";
import {
	completeRandomReview,
	currentRandomReview,
	type RandomPage,
	randomReview,
} from "../lib/personal";

export function useRandomReview({
	revision,
	active,
	onChanged,
}: {
	revision: number;
	active: boolean;
	onChanged: () => void;
}) {
	const [page, setPage] = useState<RandomPage | null>(null);
	const [checked, setChecked] = useState<number | null>(null);
	const [working, setWorking] = useState(false);
	const [opening, setOpening] = useState(false);
	const [focusRequest, setFocusRequest] = useState(false);
	const [error, setError] = useState("");
	const pending = useRef(false);
	const heading = useRef<HTMLHeadingElement>(null);
	const item = page?.item ?? null;
	const busy = working || opening || (active && checked !== revision);

	const load = useCallback(
		async (task: () => Promise<{ page: RandomPage; focus: boolean }>) => {
			if (pending.current) return;
			pending.current = true;
			setWorking(true);
			setError("");
			try {
				const result = await task();
				setPage(result.page);
				if (result.focus) setFocusRequest(true);
			} catch (error) {
				setError(errorText(error));
			} finally {
				setChecked(revision);
				pending.current = false;
				setWorking(false);
			}
		},
		[revision],
	);

	useEffect(() => {
		if (!active || checked === revision || working || opening) return;
		void load(async () => {
			const current = item
				? await currentRandomReview(item.entry.fileId)
				: null;
			if (current) return { page: current, focus: false };
			setPage(null);
			return { page: await randomReview(), focus: true };
		});
	}, [active, checked, revision, working, opening, item, load]);

	useLayoutEffect(() => {
		if (!active || busy || !focusRequest || !heading.current) return;
		heading.current.focus({ preventScroll: true });
		setFocusRequest(false);
	}, [active, busy, focusRequest]);

	async function draw() {
		if (busy) return;
		await load(async () => ({
			page: await randomReview(
				page && page.total > 1 ? item?.workId : undefined,
			),
			focus: true,
		}));
	}

	async function complete() {
		if (busy || !item) return;
		await load(async () => {
			await completeRandomReview(item.entry.fileId);
			setPage(null);
			return { page: await randomReview(), focus: true };
		});
	}

	async function open() {
		if (busy || !item) return;
		setOpening(true);
		setError("");
		try {
			await openFile(item.entry.fileId);
		} catch (error) {
			setError(errorText(error));
		} finally {
			setOpening(false);
		}
	}

	return {
		revision,
		onChanged,
		active,
		page,
		item,
		busy,
		error,
		heading,
		draw,
		complete,
		open,
	};
}
