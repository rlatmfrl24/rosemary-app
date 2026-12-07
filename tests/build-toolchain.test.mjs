import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { mkdir, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";
import { promisify } from "node:util";

const require = createRequire(import.meta.url);
const requireBuilder = createRequire(
	require.resolve("electron-builder/package.json"),
);
const requireAppBuilder = createRequire(
	requireBuilder.resolve("app-builder-lib/package.json"),
);
const run = promisify(execFile);

test("패키징 도구가 공백이 있는 경로의 파일을 ASAR에 포함한다", async (t) => {
	const root = await mkdtemp(path.join(tmpdir(), "rosemary-asar-"));
	t.after(() => rm(root, { recursive: true, force: true }));
	const source = path.join(root, "app files");
	const archive = path.join(root, "app.asar");
	await mkdir(source);
	await writeFile(path.join(source, ".manifest"), "rosemary");
	const asar = requireAppBuilder("@electron/asar");
	const asarCli = requireAppBuilder.resolve("@electron/asar/bin/asar.js");
	await run(process.execPath, [asarCli, "pack", source, archive], {
		timeout: 15_000,
	});
	assert.equal(asar.extractFile(archive, ".manifest").toString(), "rosemary");
});

test("네이티브 빌드가 내려받은 헤더의 체크섬을 검증하고 설치한다", async (t) => {
	const root = await mkdtemp(path.join(tmpdir(), "rosemary-node-headers-"));
	t.after(() => rm(root, { recursive: true, force: true }));
	const version = process.versions.node;
	const release = `node-v${version}`;
	const header = path.join("include", "node", "node.h");
	const headerSource = path.join(root, release, header);
	await mkdir(path.dirname(headerSource), { recursive: true });
	await writeFile(headerSource, "/* Rosemary build fixture */");
	const archiveName = `${release}-headers.tar.gz`;
	const archive = path.join(root, archiveName);
	await requireAppBuilder("tar").create(
		{ cwd: root, file: archive, gzip: true },
		[release],
	);
	const files = new Map([[archiveName, await readFile(archive)]]);
	if (process.platform === "win32") {
		const arch = process.arch === "ia32" ? "x86" : process.arch;
		files.set(`win-${arch}/node.lib`, Buffer.from("fixture library"));
	}
	const checksums = [...files].map(([name, bytes]) => {
		return `${createHash("sha256").update(bytes).digest("hex")}  ${name}\n`;
	});
	files.set("SHASUMS256.txt", Buffer.from(checksums.join("")));
	const server = createServer((request, response) => {
		const body = files.get(request.url?.replace(`/v${version}/`, ""));
		response.writeHead(body ? 200 : 404).end(body);
	});
	server.listen(0, "127.0.0.1");
	t.after(() => new Promise((resolve) => server.close(resolve)));
	await once(server, "listening");

	const cache = path.join(root, "headers");
	const requireRebuild = createRequire(
		requireAppBuilder.resolve("@electron/rebuild"),
	);
	const nodeGyp = requireRebuild.resolve("node-gyp/bin/node-gyp.js");
	const installArgs = [
		nodeGyp,
		"install",
		`--dist-url=http://127.0.0.1:${server.address().port}`,
		"--noproxy=127.0.0.1",
	];
	const options = { timeout: 15_000 };
	await run(process.execPath, [...installArgs, `--devdir=${cache}`], options);
	assert.equal(
		await readFile(path.join(cache, version, header), "utf8"),
		"/* Rosemary build fixture */",
	);

	const corruptChecksums = checksums
		.join("")
		.replace(/^\w{64}/, "0".repeat(64));
	files.set("SHASUMS256.txt", Buffer.from(corruptChecksums));
	const rejectedCache = path.join(root, "rejected-headers");
	await assert.rejects(
		run(
			process.execPath,
			[...installArgs, `--devdir=${rejectedCache}`],
			options,
		),
		/local checksum .* not match remote/,
	);
});
