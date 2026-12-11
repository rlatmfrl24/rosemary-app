import { useEffect, useRef, useState } from "react";
import type { ThumbnailQueue } from "../lib/thumbnail-queue";
import BookThumbnail from "./BookThumbnail";

// Observe the whole list with one observer. Offscreen rows release their image URLs.
const listeners = new WeakMap<Element, (nearby: boolean) => void>();
let observer: IntersectionObserver | undefined;

export default function ScreeningCover({
	fileId,
	queue,
}: {
	fileId: string;
	queue: ThumbnailQueue;
}) {
	const slot = useRef<HTMLSpanElement>(null);
	const [nearby, setNearby] = useState(false);
	useEffect(() => {
		const element = slot.current;
		if (!element) return;
		observer ??= new IntersectionObserver(
			(entries) => {
				for (const entry of entries)
					listeners.get(entry.target)?.(entry.isIntersecting);
			},
			{
				rootMargin: "500px 0px",
				scrollMargin: "500px 0px",
			} as IntersectionObserverInit,
		);
		listeners.set(element, setNearby);
		observer.observe(element);
		return () => {
			observer?.unobserve(element);
			listeners.delete(element);
		};
	}, []);
	return (
		<span className="screening-cover" ref={slot} aria-hidden="true">
			{nearby && <BookThumbnail fileId={fileId} queue={queue} />}
		</span>
	);
}
