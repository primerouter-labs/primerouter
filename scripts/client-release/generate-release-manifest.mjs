#!/usr/bin/env node

import { createReadStream } from "node:fs";
import { readdir, readFile, stat, writeFile } from "node:fs/promises";
import { createHash } from "node:crypto";
import { resolve } from "node:path";

const outputDirectory = resolve(process.argv[2] || "dist");
const names = (await readdir(outputDirectory))
  .filter((name) => name.endsWith(".artifact.json"))
  .sort();

if (!names.length) {
  throw new Error(`No .artifact.json files found in ${outputDirectory}`);
}

const artifacts = [];
for (const name of names) {
  const value = JSON.parse(await readFile(resolve(outputDirectory, name), "utf8"));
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
  if (value.schemaVersion !== "primerouter-artifact-manifest-v1" ||
      Object.keys(value).length !== required.length ||
      required.some((key) => value[key] === undefined || value[key] === "")) {
    throw new Error(`Incomplete artifact manifest: ${name}`);
  }
  const artifactPath = resolve(outputDirectory, value.fileName);
  const artifactStat = await stat(artifactPath);
  if (artifactStat.size !== value.sizeBytes) {
    throw new Error(`Artifact size does not match manifest: ${name}`);
  }
  if ((await sha256(artifactPath)) !== String(value.sha256).toLowerCase()) {
    throw new Error(`Artifact SHA-256 does not match manifest: ${name}`);
  }
  artifacts.push(value);
}

const identities = new Set(
  artifacts.map(
    (item) =>
      `${item.product}:${item.version}:${item.distributionKind}:${item.targetOs}:${item.targetArch}:${item.packageFormat}`,
  ),
);
if (identities.size !== artifacts.length) {
  throw new Error("Duplicate product/version/distribution/OS/architecture target");
}

const manifest = {
  schemaVersion: "primerouter-release-manifest-v1",
  artifacts,
};
await writeFile(
  resolve(outputDirectory, "release-manifest.json"),
  `${JSON.stringify(manifest, null, 2)}\n`,
);
console.log(
  `Release manifest: ${resolve(outputDirectory, "release-manifest.json")} (${artifacts.length} artifacts)`,
);

function sha256(path) {
  return new Promise((resolveDigest, reject) => {
    const digest = createHash("sha256");
    const input = createReadStream(path);
    input.on("data", (chunk) => digest.update(chunk));
    input.on("error", reject);
    input.on("end", () => resolveDigest(digest.digest("hex")));
  });
}
