import { invoke } from "@tauri-apps/api/core";
import {
	array,
	bool,
	type CatalogEntry,
	decodeCatalogEntry,
	num,
	record,
	str,
} from "./library.ts";
import { decodeRecommendation } from "./reading.ts";
import { decodeShelfWorks, type ShelfWorks } from "./shelf.ts";
export interface PersonalState {
	favorite: boolean;
	artists: { name: string; sourceName: string; following: boolean }[];
}
export interface RandomPage {
	item: { workId: string; entry: CatalogEntry; presentations: number } | null;
	total: number;
	remaining: number;
}
const name = (x: unknown) => {
	const n = str(x);
	if (!n.trim() || n.length > 800) throw new Error("작가 응답을 확인해주세요.");
	return n;
};
export function decodePersonal(x: unknown): PersonalState {
	const r = record(x);
	return {
		favorite: bool(r.favorite),
		artists: array(r.artists).map((x) => {
			const a = record(x);
			return {
				name: name(a.name),
				sourceName: name(a.sourceName),
				following: bool(a.following),
			};
		}),
	};
}
export function decodeRandom(x: unknown): RandomPage {
	const r = record(x);
	const total = num(r.total);
	const remaining = num(r.remaining);
	const i = r.item === null ? null : record(r.item);
	const item = i
		? {
				workId: str(i.workId),
				entry: decodeCatalogEntry(i.entry),
				presentations: num(i.presentations),
			}
		: null;
	if (
		remaining > total ||
		Boolean(item) !== remaining > 0 ||
		(item &&
			(!item.workId ||
				item.presentations < 1 ||
				item.entry.reviewDecision !== "unreviewed" ||
				!["store", "favorite", "favorite-artist"].includes(
					item.entry.collection,
				) ||
				item.entry.fileState !== "available"))
	)
		throw new Error("재검토 응답을 확인해주세요.");
	return { item, total, remaining };
}
export async function personalState(fileId: string) {
	return decodePersonal(await invoke("personal_state", { fileId }));
}
export async function setFavorite(fileId: string, enabled: boolean) {
	return decodePersonal(await invoke("personal_favorite", { fileId, enabled }));
}
export interface FollowedArtist {
	key: string;
	name: string;
}
export type FollowedArtistShelf = FollowedArtist & ShelfWorks;
export function decodeFollowed(x: unknown): FollowedArtist[] {
	return array(x).map((x) => {
		const r = record(x);
		return { key: name(r.key), name: name(r.name) };
	});
}
export function decodeArtistShelves(x: unknown): FollowedArtistShelf[] {
	const shelves = array(x).map((value) => {
		const shelf = record(value);
		return {
			key: name(shelf.key),
			name: name(shelf.name),
			...decodeShelfWorks(shelf),
		};
	});
	if (new Set(shelves.map(({ key }) => key)).size !== shelves.length)
		throw new Error("관심 작가 목록을 확인해주세요.");
	return shelves;
}
export async function followedArtistShelves() {
	return decodeArtistShelves(await invoke("personal_artists"));
}
export async function followArtist(name: string, enabled: boolean) {
	return decodeFollowed(await invoke("personal_follow", { name, enabled }));
}
export async function randomReview(previousWorkId?: string) {
	return decodeRandom(await invoke("personal_random", { previousWorkId }));
}

export async function currentRandomReview(fileId: string) {
	const value = await invoke("personal_random_current", { fileId });
	return value === null ? null : decodeRandom(value);
}

export function completeRandomReview(fileId: string) {
	return invoke<void>("personal_random_complete", { fileId });
}

export async function randomReviewScores(fileId: string) {
	const value = record(await invoke("personal_random_scores", { fileId }));
	const catalog = decodeRecommendation(value.catalog, undefined, true);
	const favorites = decodeRecommendation(value.favorites);
	if (favorites.reasons.some((reason) => reason.kind === "preferred_tag"))
		throw Error("즐겨찾기 점수의 근거를 확인할 수 없습니다.");
	return { catalog, favorites };
}

export interface ReviewSample {
	page: number;
	image: Blob;
}

export function decodeReviewSamples(value: ArrayBuffer): ReviewSample[] {
	const view = new DataView(value);
	const samples: ReviewSample[] = [];
	const invalid = () => Error("페이지 미리보기 형식을 확인할 수 없습니다.");
	for (let offset = 0; offset < view.byteLength; ) {
		if (view.byteLength - offset < 8 || samples.length >= 3) throw invalid();
		const page = view.getUint32(offset, true);
		const length = view.getUint32(offset + 4, true);
		const start = offset + 8;
		const end = start + length;
		if (
			page <= (samples.at(-1)?.page ?? 1) ||
			length < 8 ||
			length > 3 * 1024 * 1024 ||
			end > view.byteLength ||
			view.getUint32(start) !== 0x89504e47 ||
			view.getUint32(start + 4) !== 0x0d0a1a0a
		)
			throw invalid();
		samples.push({
			page,
			image: new Blob([value.slice(start, end)], { type: "image/png" }),
		});
		offset = end;
	}
	return samples;
}

export async function randomReviewSamples(fileId: string) {
	return decodeReviewSamples(
		await invoke<ArrayBuffer>("personal_random_samples", { fileId }),
	);
}
