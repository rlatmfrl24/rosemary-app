import "./style.css";
import { InternationalizationProvider } from "@astryxdesign/core/i18n";
import koKR from "@astryxdesign/core/locales/ko-KR.generated.js";
import { Theme } from "@astryxdesign/core/theme";
import { createRoot } from "react-dom/client";
import App from "./App";
import { defaultThemeSlug, themes } from "./astryx-themes";

const root = document.getElementById("root");
if (!root) throw new Error("앱 표시 영역이 없습니다.");
createRoot(root).render(
	<InternationalizationProvider locale="ko-KR" messages={{ "ko-KR": koKR }}>
		<Theme theme={themes[defaultThemeSlug]}>
			<App />
		</Theme>
	</InternationalizationProvider>,
);
