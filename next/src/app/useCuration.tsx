import { useEffect, useRef, useState } from "react";
import {
	type GroupFilter,
	type GroupPage,
	groups,
	type RelationKind,
	type RelationPage,
	relations,
} from "../lib/curation";
import { errorText } from "../lib/library";
export function useCuration({
	revision,
	onChanged,
	onGroup,
	active,
	initialTab = "pending",
	initialKind = null,
}: {
	revision: number;
	active: boolean;
	initialTab?: string;
	initialKind?: RelationKind | null;
	onChanged: () => void;
	onGroup: (group: GroupFilter) => void;
}) {
	const [tab, setTab] = useState(initialTab);
	const [kind, setKind] = useState<RelationKind | null>(initialKind);
	const [offset, setOffset] = useState(0);
	const [page, setPage] = useState<RelationPage | null>(null);
	const [shelves, setShelves] = useState<GroupPage | null>(null);
	const [query, setQuery] = useState("");
	const [submitted, setSubmitted] = useState("");
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const [loading, setLoading] = useState(true);
	const [selected, setSelected] = useState<string[]>([]);
	const [aliasFrom, setAliasFrom] = useState("");
	const [aliasTo, setAliasTo] = useState("");
	const [seriesName, setSeriesName] = useState("");
	const sequence = useRef(0);
	const latestRevision = useRef(revision);
	latestRevision.current = revision;
	const grouped = tab === "artist" || tab === "series";
	useEffect(() => {
		if (!active) return;
		const requestedRevision = revision;
		const ticket = ++sequence.current;
		setSelected([]);
		setLoading(true);
		setError("");
		void (async () => {
			try {
				if (grouped) {
					const p = await groups(tab, submitted, offset);
					if (
						ticket === sequence.current &&
						requestedRevision === latestRevision.current
					)
						setShelves(p);
				} else {
					const p = await relations(tab, offset, kind);
					if (
						ticket === sequence.current &&
						requestedRevision === latestRevision.current
					) {
						if (offset > 0 && offset >= p.total) {
							setOffset(Math.max(0, Math.floor((p.total - 1) / 50) * 50));
						} else {
							setPage(p);
						}
					}
				}
			} catch (e) {
				if (
					ticket === sequence.current &&
					requestedRevision === latestRevision.current
				)
					setError(errorText(e));
			} finally {
				if (
					ticket === sequence.current &&
					requestedRevision === latestRevision.current
				)
					setLoading(false);
			}
		})();
		return () => {
			sequence.current++;
		};
	}, [tab, grouped, submitted, offset, revision, active, kind]);
	function reloadCandidates() {
		setPage(null);
		setLoading(true);
		onChanged();
	}
	async function run(f: () => Promise<unknown>) {
		setBusy(true);
		setError("");
		try {
			await f();
			setSelected([]);
			onChanged();
		} catch (e) {
			setError(errorText(e));
		} finally {
			setBusy(false);
		}
	}
	const total = (grouped ? shelves : page)?.total ?? 0;
	return {
		onChanged,
		onGroup,
		tab,
		setTab,
		kind,
		setKind,
		reloadCandidates,
		offset,
		setOffset,
		page,
		setPage,
		shelves,
		setShelves,
		query,
		setQuery,
		setSubmitted,
		error,
		busy,
		loading,
		selected,
		setSelected,
		aliasFrom,
		setAliasFrom,
		aliasTo,
		setAliasTo,
		seriesName,
		setSeriesName,
		grouped,
		total,
		run,
	};
}
