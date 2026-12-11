import { defineTheme } from "@astryxdesign/core/theme";
import { neutralTheme } from "@astryxdesign/theme-neutral/built";

const desktopFont = { family: "system-ui", fallbacks: "sans-serif" };

export const rosemaryTheme = defineTheme({
	name: "rosemary",
	extends: neutralTheme,
	typography: {
		body: desktopFont,
		heading: desktopFont,
	},
	tokens: {
		"--radius-element": "var(--radius-inner)",
	},
});
