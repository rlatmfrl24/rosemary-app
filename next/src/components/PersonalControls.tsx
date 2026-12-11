import { Banner } from "@astryxdesign/core/Banner";
import { ToggleButton } from "@astryxdesign/core/ToggleButton";
import { type ReactNode, useEffect, useRef, useState } from "react";
import { type CatalogEntry, errorText } from "../lib/library";
import {
	followArtist,
	type PersonalState,
	personalState,
	setFavorite,
} from "../lib/personal";

const star = {
	isIconOnly: true,
	icon: (
		<span className="personal-star" aria-hidden="true">
			☆
		</span>
	),
	pressedIcon: (
		<span className="personal-star" aria-hidden="true">
			★
		</span>
	),
};

export default function PersonalControls({
	fileId,
	revision,
	onChanged,
	viewerAction,
	afterActions,
	disabled = false,
	reviewHeader,
	missingArtistAction,
}: {
	fileId: string;
	revision: number;
	onChanged: () => void;
	viewerAction?: ReactNode;
	afterActions?: ReactNode;
	disabled?: boolean;
	reviewHeader?: Pick<CatalogEntry, "title" | "artists">;
	missingArtistAction?: ReactNode;
}) {
	const [value, setValue] = useState<PersonalState | null>(null);
	const [busy, setBusy] = useState(false);
	const [error, setError] = useState("");
	const pending = useRef(false);
	const version = useRef(revision);
	version.current = revision;
	useEffect(() => {
		let current = true;
		setError("");
		void personalState(fileId)
			.then((v) => {
				if (current && revision === version.current) setValue(v);
			})
			.catch((e) => {
				if (current && revision === version.current) setError(errorText(e));
			});
		return () => {
			current = false;
		};
	}, [fileId, revision]);
	async function run(action: () => Promise<unknown>) {
		if (pending.current || disabled) return;
		pending.current = true;
		setBusy(true);
		setError("");
		try {
			await action();
			setValue(await personalState(fileId));
			onChanged();
		} catch (e) {
			setError(errorText(e));
		} finally {
			pending.current = false;
			setBusy(false);
		}
	}
	const favoriteLabel = value?.favorite ? "즐겨찾기 해제" : "작품 즐겨찾기";
	const favorite = (
		<ToggleButton
			{...(reviewHeader && star)}
			label={reviewHeader ? "작품 즐겨찾기" : favoriteLabel}
			tooltip={reviewHeader ? favoriteLabel : undefined}
			size={reviewHeader ? "md" : "sm"}
			isDisabled={disabled || !value || (!reviewHeader && busy)}
			aria-disabled={reviewHeader && busy ? true : undefined}
			isPressed={value?.favorite ?? false}
			onPressedChange={(pressed) =>
				void run(() => setFavorite(fileId, pressed))
			}
		/>
	);
	function artistToggle(
		artist: PersonalState["artists"][number],
		name: string,
	) {
		const label = `${artist.following ? "관심 작가 해제" : "관심 작가 지정"}: ${name}`;
		return (
			<ToggleButton
				{...(reviewHeader && star)}
				key={artist.sourceName}
				label={
					viewerAction && value?.artists.length === 1 ? "관심 작가" : label
				}
				aria-label={label}
				tooltip={reviewHeader ? label : undefined}
				size="sm"
				isDisabled={disabled || (!reviewHeader && busy)}
				aria-disabled={reviewHeader && busy ? true : undefined}
				isPressed={artist.following}
				onPressedChange={(pressed) =>
					void run(() => followArtist(artist.sourceName, pressed))
				}
			/>
		);
	}
	return (
		<section
			className={
				reviewHeader
					? "personal-controls review-personal-controls"
					: "personal-controls"
			}
			aria-label="관심 표시"
			aria-busy={busy}
		>
			{reviewHeader ? (
				<>
					<div className="review-detail-title">
						<h2 id="book-detail-title">{reviewHeader.title}</h2>
						{favorite}
					</div>
					{reviewHeader.artists.length > 0 ? (
						<ul
							className="review-artist-list book-detail-meta"
							aria-label="작가"
						>
							{reviewHeader.artists.map((name) => {
								const artist = value?.artists.find(
									(entry) => entry.name === name || entry.sourceName === name,
								);
								return (
									<li className="review-artist" key={name}>
										<span>{name}</span>
										{artist && artistToggle(artist, name)}
									</li>
								);
							})}
						</ul>
					) : (
						<div className="review-artist book-detail-meta">
							<span>작가 미상</span>
							{missingArtistAction}
						</div>
					)}
				</>
			) : (
				<fieldset
					className={viewerAction ? "library-work-actions" : "curation-actions"}
					aria-label={viewerAction ? "선택 작품 작업" : "관심 작품과 작가"}
				>
					{viewerAction}
					{favorite}
					{value?.artists.map((artist) => artistToggle(artist, artist.name))}
					{afterActions}
				</fieldset>
			)}
			{error && <Banner role="alert" status="error" title={error} />}
		</section>
	);
}
