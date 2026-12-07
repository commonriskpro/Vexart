import { cpus, platform, release, totalmem } from "node:os"

/** Where a reference was measured. References are per machine class; this is what to compare before trusting one. */
export function machineInfo() {
  return {
    cpu: cpus()[0]?.model ?? "unknown",
    cores: cpus().length,
    memoryGB: Math.round(totalmem() / 2 ** 30),
    os: `${platform()} ${release()}`,
    arch: process.arch,
    bun: Bun.version,
  }
}
