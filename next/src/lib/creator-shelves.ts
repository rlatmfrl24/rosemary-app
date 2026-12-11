import { invoke } from "@tauri-apps/api/core";
import { array, bool, nullable, num, record, str } from "./library.ts";

export const creatorTypes = {
	artist: "작가",
	circle: "서클",
	joint: "공동 명의",
	uncredited: "분류",
} as const;
export type CreatorKind = keyof typeof creatorTypes;
export const initialCreatorView = {
	query: "",
	kind: "all" as CreatorKind | "all",
	only: false,
	selected: "",
	page: 0,
	offset: 0,
	series: "",
	volumeOffset: 0,
};
const roles = {
	artist: "작가",
	primary: "주 작가",
	circle: "서클 명의",
	joint: "공동 명의",
	storage: "보관 명의",
} as const;
export interface Creator {
	kind: CreatorKind;
	key: string;
	name: string;
	following: boolean;
	workCount: number;
}
export interface CreatorSeries {
	id: string;
	name: string;
	registeredName: string;
	workCount: number;
	matched: number;
	role: keyof typeof roles | null;
}
export interface CreatorBook {
	fileId: string;
	title: string;
	language: string | null;
	pages: number | null;
	position: number | null;
	artists: string[];
	circles: string[];
}
export interface CreatorPage {
	items: CreatorBook[];
	total: number;
	offset: number;
}
export interface CreatorShelf {
	series: CreatorSeries[];
	singles: CreatorPage;
}
export const CREATOR_PAGE = 40;
function field<T extends object>(o: T, v: unknown): keyof T {
	if (typeof v !== "string" || !Object.hasOwn(o, v))
		throw new Error("서가 명의 유형을 확인해주세요.");
	return v as keyof T;
}
function id(v: unknown) {
	const s = str(v);
	if (!s || s.length > 128) throw new Error("서가의 작품 정보를 확인해주세요.");
	return s;
}
export function decodeCreators(raw: unknown): Creator[] {
	return array(raw).map((x) => {
		const r = record(x);
		return {
			kind: field(creatorTypes, r.kind),
			key: str(r.key),
			name: str(r.name),
			following: bool(r.following),
			workCount: num(r.workCount),
		};
	});
}
function decodeBooks(x: unknown): CreatorPage {
	const r = record(x);
	const total = num(r.total);
	const offset = num(r.offset);
	const items = array(r.items).map((x) => {
		const b = record(x);
		return {
			fileId: id(b.fileId),
			title: str(b.title),
			language: nullable(b.language),
			pages: b.pages === null ? null : num(b.pages),
			position: b.position === null ? null : num(b.position),
			artists: array(b.artists).map(str),
			circles: array(b.circles).map(str),
		};
	});
	if (
		offset % CREATOR_PAGE ||
		items.length !== Math.min(CREATOR_PAGE, Math.max(0, total - offset))
	)
		throw Error("서가의 쪽 범위를 확인해주세요.");
	return { items, total, offset };
}
export const creatorDirectory = async () =>
	decodeCreators(await invoke("creator_directory"));
export async function creatorShelf(
	kind: CreatorKind,
	key: string,
	offset: number,
): Promise<CreatorShelf> {
	const r = record(await invoke("creator_shelf", { kind, key, offset }));
	return {
		series: array(r.series).map((x) => {
			const s = record(x);
			return {
				id: id(s.id),
				name: str(s.name),
				registeredName: str(s.registeredName),
				workCount: num(s.workCount),
				matched: num(s.matched),
				role: s.role === null ? null : field(roles, s.role),
			};
		}),
		singles: decodeBooks(r.singles),
	};
}
export const creatorSeriesBooks = async (id: string, offset: number) =>
	decodeBooks(await invoke("creator_series_books", { id, offset }));
export const followCreator = (
	kind: CreatorKind,
	name: string,
	enabled: boolean,
) => invoke<void>("creator_follow", { kind, name, enabled });
export function seriesCredit(s: CreatorSeries) {
	if (s.role && s.role !== "artist") return roles[s.role];
	return !s.role && s.matched < s.workCount ? `참여 ${s.matched}권` : "";
}
