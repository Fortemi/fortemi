// Also used by runners that can reuse node_modules without running npm ci.
if (Number(process.versions.node.split('.')[0]) < 24) {
  console.error(`Node.js 24+ required. Found ${process.version} at ${process.execPath}.`);
  process.exit(2);
}
