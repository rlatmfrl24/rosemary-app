import { Icon } from "@astryxdesign/core/Icon";
import { MoreMenu } from "@astryxdesign/core/MoreMenu";
import { TextInput } from "@astryxdesign/core/TextInput";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { GroupFilter } from "../lib/curation";
import { errorText } from "../lib/library";
import {
	type FollowedArtistShelf,
	followArtist,
	followedArtistShelves,
} from "../lib/personal";
import ShelfBrowser from "./ShelfBrowser";

type ArtistView = { query: string; artistKey: string };
const searchKey = (value: string) =>
	value.normalize("NFKC").toLowerCase().trim().replace(/\s+/g, " ");

export default function FollowedArtists({
	revision,
	view,
	onViewChange,
	onChanged,
	onGroup,
}: {
	revision: number;
	view: ArtistView;
	onViewChange: (view: ArtistView) => void;
	onChanged: () => void;
	onGroup: (g: GroupFilter, fileId?: string) => void;
}) {
	const [artists, setArtists] = useState<FollowedArtistShelf[] | null>(null);
	const [error, setError] = useState("");
	const [busy, setBusy] = useState(false);
	const requests = useRef(0);
	const latestRevision = useRef(revision);
	latestRevision.current = revision;
	const rows = useRef<HTMLUListElement>(null);
	const search = useRef<HTMLInputElement>(null);
	const focusAfterUnfollow = useRef(false);
	const query = searchKey(view.query);
	const visible = (artists ?? [])
		.filter((artist) => searchKey(artist.name).includes(query))
		.map((artist) => ({ ...artist, id: artist.key }));
	const selected =
		visible.find((artist) => artist.id === view.artistKey) ?? visible[0];
	const selectedKey = selected?.id;

	useEffect(() => {
		const ticket = ++requests.current;
		void followedArtistShelves()
			.then((a) => {
				if (
					ticket === requests.current &&
					revision === latestRevision.current
				) {
					setArtists(a);
					setError("");
				}
			})
			.catch((e) => {
				if (ticket === requests.current && revision === latestRevision.current)
					setError(errorText(e));
			});
		return () => {
			requests.current++;
		};
	}, [revision]);

	useLayoutEffect(() => {
		if (!focusAfterUnfollow.current) return;
		focusAfterUnfollow.current = false;
		const target = selectedKey
			? rows.current?.querySelector<HTMLButtonElement>(
					'button[aria-pressed="true"]',
				)
			: search.current;
		target?.focus();
	}, [selectedKey]);

	async function unfollow(artist: FollowedArtistShelf) {
		setBusy(true);
		try {
			const following = await followArtist(artist.key, false);
			const keys = new Set(following.map(({ key }) => key));
			requests.current++;
			focusAfterUnfollow.current = true;
			setArtists(
				(current) => current?.filter(({ key }) => keys.has(key)) ?? null,
			);
			setError("");
			onChanged();
		} catch (e) {
			setError(errorText(e));
		} finally {
			setBusy(false);
		}
	}

	let status: string | undefined;
	if (!artists && !error) status = "관심 작가를 불러오는 중…";
	if (artists && !visible.length)
		status = artists.length
			? "검색 결과가 없습니다."
			: "지정한 관심 작가가 없습니다.";

	return (
		<ShelfBrowser
			kind="artist"
			title={
				artists
					? `관심 작가 · ${artists.length.toLocaleString("ko-KR")}명`
					: "관심 작가"
			}
			search={
				<TextInput
					ref={search}
					type="search"
					label="작가 검색"
					isLabelHidden
					placeholder="작가 검색"
					startIcon={<Icon icon="search" />}
					value={view.query}
					onChange={(query) => onViewChange({ ...view, query })}
				/>
			}
			items={visible}
			selected={selected}
			error={error}
			status={status}
			revision={revision}
			listRef={rows}
			onSelect={(artistKey) => onViewChange({ ...view, artistKey })}
			onGroup={onGroup}
			actions={
				selected && (
					<MoreMenu
						label={`${selected.name} 관리`}
						size="sm"
						alignment="end"
						presentation="popover"
						isDisabled={busy}
						items={[
							{ label: "관심 해제", onClick: () => void unfollow(selected) },
						]}
					/>
				)
			}
		/>
	);
}
