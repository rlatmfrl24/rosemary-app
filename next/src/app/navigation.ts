export type AppPage =
	| "intake"
	| "review"
	| "library"
	| "random"
	| "curation"
	| "settings";
export type SettingsSection = "paths" | "intake" | "notifications" | "recovery";
export const pages: Record<AppPage, string> = {
	intake: "수집·다운로드",
	review: "신작 검토",
	library: "장서",
	random: "랜덤 재검토",
	curation: "작품 정리",
	settings: "설정",
};
export const settingsSections: Record<SettingsSection, string> = {
	paths: "경로",
	intake: "수집 조건",
	notifications: "알림",
	recovery: "백업·복원",
};
