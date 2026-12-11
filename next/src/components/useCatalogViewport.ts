import { type RefObject, useLayoutEffect, useRef, useState } from "react";
import type { CatalogPosition } from "../app/useLibrary";

const GAP = 12;
const OVERSCAN = 3;
const MIN_COVER_WIDTH = 148;
const MAX_COLUMNS = 6;
const GRID_CARD_CAPTION_AND_ACTIONS_HEIGHT = 76;

export function useCatalogViewport(
	listRef: RefObject<HTMLUListElement | null>,
	active: boolean,
	total: number,
	{ thumbnails, grid }: { thumbnails: boolean; grid: boolean },
	restore: CatalogPosition,
	position: RefObject<CatalogPosition>,
	onPosition: (position: CatalogPosition) => void,
) {
	const [{ width, height }, setSize] = useState({ width: 800, height: 660 });
	const [scrollTop, setScrollTop] = useState(0);
	const lastPosition = useRef(position.current);
	const applied = useRef<CatalogPosition | null>(null);
	const columns = grid
		? Math.max(
				1,
				Math.min(
					MAX_COLUMNS,
					Math.floor((width + GAP) / (MIN_COVER_WIDTH + GAP)),
				),
			)
		: 1;
	const columnWidth = grid
		? Math.max(1, Math.floor((width - (columns - 1) * GAP) / columns))
		: null;
	const rowHeight =
		columnWidth === null
			? thumbnails
				? 168
				: 120
			: Math.round((columnWidth * 4) / 3) +
				GRID_CARD_CAPTION_AND_ACTIONS_HEIGHT;
	const stride = rowHeight + GAP;

	useLayoutEffect(() => {
		const list = listRef.current;
		if (!active || !list) return;
		const measure = () => {
			const width = list.clientWidth;
			const height = list.clientHeight;
			setSize((previous) =>
				previous.width === width && previous.height === height
					? previous
					: { width, height },
			);
		};
		const observer = new ResizeObserver(measure);
		measure();
		observer.observe(list);
		return () => observer.disconnect();
	}, [active, listRef]);

	useLayoutEffect(() => {
		const list = listRef.current;
		if (!active || !list) return;
		const next =
			applied.current === null || applied.current === restore
				? lastPosition.current
				: restore;
		applied.current = restore;
		lastPosition.current = next;
		list.scrollTop =
			Math.floor(next.index / columns) * stride +
			Math.min(next.inset, stride - 1);
		setScrollTop(list.scrollTop);
	}, [active, listRef, columns, stride, restore]);

	function onScroll() {
		const top = listRef.current?.scrollTop ?? 0;
		setScrollTop(top);
		const row = Math.floor(top / stride);
		const next = { index: row * columns, inset: top - row * stride };
		lastPosition.current = next;
		onPosition(next);
	}

	function reveal(index: number) {
		const list = listRef.current;
		if (!list || index < 0) return;
		const top = Math.floor(index / columns) * stride;
		if (top < list.scrollTop) list.scrollTop = top;
		else if (top + rowHeight > list.scrollTop + list.clientHeight)
			list.scrollTop = top + rowHeight - list.clientHeight;
		onScroll();
	}

	const firstRow = Math.min(
		Math.max(0, Math.ceil(total / columns) - 1),
		Math.floor(scrollTop / stride),
	);
	const first = firstRow * columns;
	const start = Math.max(0, firstRow - OVERSCAN) * columns;
	const end = Math.min(
		total,
		(Math.max(firstRow + 1, Math.ceil((scrollTop + height) / stride)) +
			OVERSCAN) *
			columns,
	);
	return {
		first,
		start,
		end,
		rowHeight,
		stride,
		columns,
		columnWidth,
		gap: GAP,
		onScroll,
		reveal,
	};
}
