#!/usr/bin/env node

import { createReadStream } from "node:fs";
import {
  copyFile,
  mkdtemp,
  readdir,
  readFile,
  rm,
  stat,
  writeFile,
} from "node:fs/promises";
import { createHash } from "node:crypto";
import { basename, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

const outputDirectory = resolve(process.argv[2] || "dist");
const sidecarNames = (await readdir(outputDirectory))
  .filter((name) => name.endsWith(".artifact.json"))
  .sort();

if (!sidecarNames.length) {
  throw new Error(`No .artifact.json files found in ${outputDirectory}`);
}

const groups = new Map();
for (const sidecarName of sidecarNames) {
  const artifact = JSON.parse(
    await readFile(join(outputDirectory, sidecarName), "utf8"),
  );
  validateArtifactManifest(artifact, sidecarName);
  const artifactPath = join(outputDirectory, artifact.fileName);
  const artifactStat = await stat(artifactPath);
  if (artifactStat.size !== artifact.sizeBytes) {
    throw new Error(`Artifact size does not match manifest: ${sidecarName}`);
  }
  if ((await sha256(artifactPath)) !== String(artifact.sha256).toLowerCase()) {
    throw new Error(`Artifact SHA-256 does not match manifest: ${sidecarName}`);
  }
  const key = `${artifact.product}:${artifact.version}`;
  groups.set(key, [...(groups.get(key) || []), artifact]);
}

for (const artifacts of groups.values()) {
  const identities = new Set(
    artifacts.map(
      (item) =>
        `${item.distributionKind}:${item.targetOs}:${item.targetArch}:${item.packageFormat}`,
    ),
  );
  if (identities.size !== artifacts.length) {
    throw new Error(
      `Duplicate release target for ${artifacts[0].product} ${artifacts[0].version}`,
    );
  }
  assertCompleteReleaseMatrix(artifacts);

  const staging = await mkdtemp(join(outputDirectory, ".release-bundle-"));
  try {
    const manifest = {
      schemaVersion: "primerouter-release-manifest-v1",
      artifacts,
    };
    await writeFile(
      join(staging, "release-manifest.json"),
      `${JSON.stringify(manifest, null, 2)}\n`,
    );
    for (const artifact of artifacts) {
      await copyFile(
        join(outputDirectory, artifact.fileName),
        join(staging, artifact.fileName),
      );
    }

    const productSlug = String(artifacts[0].product)
      .toLowerCase()
      .replaceAll("_", "-");
    const bundleName = `primerouter-${productSlug}-${artifacts[0].version}-release-bundle.tar.gz`;
    const bundlePath = join(outputDirectory, bundleName);
    const result = spawnSync(
      "tar",
      [
        "-C",
        staging,
        "-czf",
        bundlePath,
        "release-manifest.json",
        ...artifacts.map((item) => item.fileName),
      ],
      {
        stdio: "inherit",
        env: { ...process.env, COPYFILE_DISABLE: "1" },
      },
    );
    if (result.error) throw result.error;
    if (result.status !== 0) {
      throw new Error(`tar failed with exit code ${result.status}`);
    }
    console.log(
      `Release bundle: ${bundlePath} (${artifacts.length} artifacts, ${basename(bundlePath)})`,
    );
  } finally {
    await rm(staging, { recursive: true, force: true });
  }
}

function assertCompleteReleaseMatrix(artifacts) {
  const identities = new Set(
    artifacts.map(
      (item) =>
        `${item.distributionKind}:${item.targetOs}:${item.targetArch}:${item.packageFormat}`,
    ),
  );
  const missing = [];
  for (const os of ["linux", "macos", "windows"]) {
    const desktopFormats = {linux: ["deb", "rpm"], macos: ["dmg", "tar.gz"], windows: ["nsis"]}[os];
    for (const arch of ["amd64", "arm64"]) {
      for (const [distribution, formats] of [["STANDALONE", ["tar.gz"]], ["DESKTOP", desktopFormats]]) {
        for (const format of formats) {
          if (!identities.has(`${distribution}:${os}:${arch}:${format}`)) missing.push(`${distribution}/${os}/${arch}/${format}`);
        }
      }
    }
  }
  if (missing.length) {
    throw new Error(
      `Incomplete release matrix for ${artifacts[0].product} ${artifacts[0].version}: ${missing.join(", ")}`,
    );
  }
}

function validateArtifactManifest(value, name) {
  const required = [
    "schemaVersion",
    "product",
    "version",
    "distributionKind",
    "targetOs",
    "targetArch",
    "packageFormat",
    "fileName",
    "contentType",
    "sizeBytes",
    "sha256",
    "signatureB64",
  ];
  if (
    value.schemaVersion !== "primerouter-artifact-manifest-v1" ||
    Object.keys(value).length !== required.length ||
    required.some((key) => value[key] === undefined || value[key] === "") ||
    basename(value.fileName) !== value.fileName
  ) {
    throw new Error(`Incomplete artifact manifest: ${name}`);
  }
}

function sha256(path) {
  return new Promise((resolveDigest, reject) => {
    const digest = createHash("sha256");
    const input = createReadStream(path);
    input.on("data", (chunk) => digest.update(chunk));
    input.on("error", reject);
    input.on("end", () => resolveDigest(digest.digest("hex")));
  });
}
