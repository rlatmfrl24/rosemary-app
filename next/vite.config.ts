import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
	plugins: [react(), tailwindcss()],
	build: {
		rolldownOptions: {
			output: {
				// Astryx creates shared React contexts during module evaluation.
				strictExecutionOrder: true,
				codeSplitting: {
					groups: [
						{
							name: "react-runtime",
							test: /[\\/]node_modules[\\/](react|react-dom|scheduler)[\\/]/,
							includeDependenciesRecursively: false,
						},
						{
							name: "astryx-interaction",
							test: /[\\/]@astryxdesign[\\/]core[\\/]dist[\\/](gestures|motion)[\\/]/,
							includeDependenciesRecursively: false,
						},
					],
				},
			},
		},
	},
	clearScreen: false,
	optimizeDeps: { entries: ["index.html"] },
	server: {
		host: "127.0.0.1",
		port: 17420,
		strictPort: true,
		watch: { ignored: /[/\\](?:target|\.verification)(?:[/\\]|$)/ },
	},
});
