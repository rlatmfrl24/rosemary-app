import { useEffect, useRef, useState } from "react";
import {
	type SeriesShelfFilter,
	type SeriesShelfPage,
	seriesShelves,
} from "../lib/curation";
import { errorText } from "../lib/library";
export function useSeries({
	revision,
	active,
}: {
	revision: number;
	active: boolean;
}) {
	const [text, setText] = useState("");
	const [query, setQuery] = useState("");
	const [offset, setOffset] = useState(0);
	const [seriesId, setSeriesId] = useState("");
	const [filter, setFilter] = useState<SeriesShelfFilter>("all");
	const [volumes, setVolumes] = useState<{ id: string; offset: number } | null>(
		null,
	);
	const [result, setResult] = useState<{
		query: string;
		offset: number;
		filter: SeriesShelfFilter;
		page: SeriesShelfPage;
	} | null>(null);
	const [error, setError] = useState("");
	const version = useRef(revision);
	version.current = revision;
	useEffect(() => {
		if (!active) return;
		let current = true;
		setError("");
		void seriesShelves(query, offset, filter)
			.then((p) => {
				if (current && revision === version.current)
					setResult({ query, offset, filter, page: p });
			})
			.catch((e) => {
				if (current && revision === version.current) setError(errorText(e));
			});
		return () => {
			current = false;
		};
	}, [query, offset, filter, revision, active]);
	const page =
		result?.query === query &&
		result.offset === offset &&
		result.filter === filter
			? result.page
			: null;
	return {
		text,
		setText,
		filter,
		setFilter,
		volumes,
		setVolumes,
		query,
		setQuery,
		setOffset,
		page,
		error,
		revision,
		seriesId,
		setSeriesId,
	};
}
