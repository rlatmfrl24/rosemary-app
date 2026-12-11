import {
	type FocusEvent,
	type RefObject,
	useCallback,
	useEffect,
	useLayoutEffect,
	useRef,
} from "react";
import { errorText } from "../lib/library";
import {
	type ReviewScreening,
	type ScreeningPosition,
	saveScreeningPosition,
} from "../lib/review-session";

const rowSelector = "button.screening-work[value]";

function firstVisible(list: HTMLUListElement, top: number) {
	// The screening list is one ordered column. A binary search avoids measuring
	// every card for each scroll event in a large incoming collection.
	let low = 0;
	let high = list.children.length;
	while (low < high) {
		const middle = Math.floor((low + high) / 2);
		const row = list.children[middle];
		if (row.getBoundingClientRect().bottom <= top) low = middle + 1;
		else high = middle;
	}
	return list.children[low]?.querySelector<HTMLButtonElement>(rowSelector);
}

export function useScreeningPosition(
	list: RefObject<HTMLUListElement | null>,
	ready: boolean,
	onError: (message: string) => void,
) {
	const value = useRef<ScreeningPosition>({
		anchorFileId: null,
		anchorFocused: false,
		sortOrder: "personalized",
	});
	const initialized = useRef(false);
	const restoreFrom = useRef<ReviewScreening | null>(null);
	const dirty = useRef(false);
	const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
	const lastWrite = useRef<Promise<void>>(Promise.resolve());
	const restoring = useRef(false);

	const flush = useCallback(() => {
		if (timer.current !== null) clearTimeout(timer.current);
		timer.current = null;
		if (!dirty.current) return lastWrite.current;
		dirty.current = false;
		const snapshot = value.current;
		const write = saveScreeningPosition(snapshot).catch((error) => {
			if (value.current === snapshot) dirty.current = true;
			throw error;
		});
		lastWrite.current = write;
		return write;
	}, []);

	const queue = useCallback(
		(next: ScreeningPosition, delay: number) => {
			const before = value.current;
			if (
				before.anchorFileId === next.anchorFileId &&
				before.anchorFocused === next.anchorFocused &&
				before.sortOrder === next.sortOrder &&
				!dirty.current
			)
				return;
			value.current = next;
			dirty.current = true;
			if (timer.current !== null) clearTimeout(timer.current);
			if (delay === 0) void flush().catch((error) => onError(errorText(error)));
			else
				timer.current = setTimeout(
					() => void flush().catch((error) => onError(errorText(error))),
					delay,
				);
		},
		[flush, onError],
	);

	useEffect(() => {
		const save = () => {
			void flush().catch((error) => onError(errorText(error)));
		};
		const hidden = () => {
			if (document.visibilityState === "hidden") save();
		};
		window.addEventListener("pagehide", save);
		document.addEventListener("visibilitychange", hidden);
		return () => {
			window.removeEventListener("pagehide", save);
			document.removeEventListener("visibilitychange", hidden);
			save();
		};
	}, [flush, onError]);

	const restore = useCallback((draft: ReviewScreening) => {
		value.current = {
			anchorFileId: draft.anchorFileId,
			anchorFocused: draft.anchorFocused,
			sortOrder: draft.sortOrder,
		};
		restoreFrom.current = draft;
		initialized.current = true;
	}, []);

	useLayoutEffect(() => {
		const draft = restoreFrom.current;
		const rows = list.current;
		const scroll = rows?.parentElement;
		if (!ready || !draft || !rows || !scroll || !rows.children.length) return;
		// Wait for the restored sorting preference and the current reading query.
		const frame = requestAnimationFrame(() => {
			if (restoreFrom.current !== draft || !rows.isConnected) return;
			restoreFrom.current = null;
			const saved = draft.anchorFileId
				? rows.querySelector<HTMLButtonElement>(
						`${rowSelector}[value="${CSS.escape(draft.anchorFileId)}"]`,
					)
				: null;
			const legacyIndex = Math.min(draft.page * 40, rows.children.length - 1);
			const target =
				saved ??
				(draft.page > 0
					? rows.children[legacyIndex]?.querySelector<HTMLButtonElement>(
							rowSelector,
						)
					: null);
			if (!target) return;
			restoring.current = true;
			if (saved && draft.anchorFocused) target.focus({ preventScroll: true });
			const row = target.closest("li") ?? target;
			scroll.scrollTop +=
				row.getBoundingClientRect().top -
				scroll.getBoundingClientRect().top -
				scroll.clientTop;
			requestAnimationFrame(() => {
				restoring.current = false;
			});
		});
		return () => cancelAnimationFrame(frame);
	});

	const onFocus = (event: FocusEvent<HTMLUListElement>) => {
		if (
			!ready ||
			!initialized.current ||
			restoring.current ||
			!(event.target instanceof HTMLButtonElement) ||
			!event.target.matches(rowSelector)
		)
			return;
		restoreFrom.current = null;
		queue(
			{
				...value.current,
				anchorFileId: event.target.value,
				anchorFocused: true,
			},
			0,
		);
	};

	const onScroll = () => {
		const rows = list.current;
		const container = rows?.parentElement;
		if (
			!ready ||
			!initialized.current ||
			restoring.current ||
			restoreFrom.current ||
			!rows ||
			!container
		)
			return;
		const bounds = container.getBoundingClientRect();
		const focused = document.activeElement;
		if (
			focused instanceof HTMLButtonElement &&
			focused.matches(rowSelector) &&
			rows.contains(focused)
		) {
			const item = focused.getBoundingClientRect();
			if (item.top >= bounds.top && item.bottom <= bounds.bottom) return;
		}
		const row = firstVisible(rows, bounds.top + container.clientTop);
		if (row)
			queue(
				{ ...value.current, anchorFileId: row.value, anchorFocused: false },
				120,
			);
	};
	const setSort = (sortOrder: string) => {
		if (
			sortOrder !== "title" &&
			sortOrder !== "registered" &&
			sortOrder !== "personalized"
		)
			return;
		restoreFrom.current = null;
		queue({ anchorFileId: null, anchorFocused: false, sortOrder }, 0);
	};
	return { restore, onFocus, onScroll, setSort, flush };
}
