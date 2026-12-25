import { spawnSync } from "node:child_process";
import { mkdtemp, mkdir, copyFile, rm } from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const source = path.join(root, "assets", "icons", "lancube-desktop-icon.svg");
const sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024];
const temporaryRoot = await mkdtemp(path.join(os.tmpdir(), "lancube-icons-"));
const standardOutput = path.join(temporaryRoot, "standard");
const pngOutput = path.join(temporaryRoot, "png");

function run(command, args) {
  const result = spawnSync(command, args, {
    cwd: root,
    stdio: "inherit",
    windowsHide: true,
  });

  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${command} exited with status ${result.status}`);
  }
}

async function copyGenerated(sourcePath, destinationPath) {
  await mkdir(path.dirname(destinationPath), { recursive: true });
  await copyFile(sourcePath, destinationPath);
}

try {
  // The Tauri CLI supplies native ICO and ICNS encoders on every host platform.
  run(process.execPath, ["run", "tauri", "icon", source, "-o", standardOutput]);
  run(process.execPath, [
    "run",
    "tauri",
    "icon",
    source,
    "-o",
    pngOutput,
    "-p",
    sizes.join(","),
  ]);

  await copyGenerated(
    path.join(standardOutput, "icon.icns"),
    path.join(root, "assets", "icons", "icon.icns"),
  );
  await copyGenerated(
    path.join(standardOutput, "icon.ico"),
    path.join(root, "assets", "icons", "lancube.ico"),
  );
  await copyGenerated(
    path.join(standardOutput, "icon.ico"),
    path.join(root, "assets", "public", "favicon.ico"),
  );
  await copyGenerated(
    path.join(pngOutput, "32x32.png"),
    path.join(root, "assets", "public", "favicon.png"),
  );
  await copyGenerated(
    path.join(pngOutput, "512x512.png"),
    path.join(root, "assets", "icons", "lancube-desktop-icon.png"),
  );

  for (const size of [16, 24, 32, 48, 64, 256]) {
    await copyGenerated(
      path.join(pngOutput, `${size}x${size}.png`),
      path.join(root, "assets", "icons", "windows", `${size}.png`),
    );
  }

  const iconset = path.join(root, "assets", "icons", "mac-linux", "icon.iconset");
  const iconsetFiles = [
    [16, "icon_16x16.png"],
    [32, "icon_16x16@2x.png"],
    [32, "icon_32x32.png"],
    [64, "icon_32x32@2x.png"],
    [128, "icon_128x128.png"],
    [256, "icon_128x128@2x.png"],
    [256, "icon_256x256.png"],
    [512, "icon_256x256@2x.png"],
    [512, "icon_512x512.png"],
    [1024, "icon_512x512@2x.png"],
  ];

  for (const [size, filename] of iconsetFiles) {
    await copyGenerated(
      path.join(pngOutput, `${size}x${size}.png`),
      path.join(iconset, filename),
    );
  }

  console.log("Generated desktop, Windows, and macOS/Linux icons from the SVG source.");
} finally {
  await rm(temporaryRoot, { recursive: true, force: true });
}
