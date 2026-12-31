// 构建已审阅的内核兼容数据。只签输入中的确切版本，不查询或执行任何 CLI。
import { clientSchemas, type KernelManifest } from "@coda/contracts/clientPolicy";
import { builtinAcpVendors } from "@coda/contracts/harnessAcp";
import { mkdirSync, readFileSync, writeAtomicSync } from "@coda/file";
import { isAbsolute, join } from "node:path";
import { loadSigningKey, signPayload, verifySignedPayload } from "./updateSigning";

function pathFrom(name: string) {
  const path = process.env[name];
  if (!path || !isAbsolute(path)) throw new Error(`请用 ${name} 指定绝对路径`);
  return path;
}

const version = /^(?:0|[1-9]\d{0,14})\.(?:0|[1-9]\d{0,14})\.(?:0|[1-9]\d{0,14})(?:-(?:dev|alpha|beta|rc)\.[1-9]\d{0,14})?$/;
function validate(data: KernelManifest) {
  const now = Math.floor(Date.now() / 1000);
  if (data.kind !== "kernelCompatibility" || data.schema !== 1 || data.revision < 1
    || data.issued <= 0 || data.issued > now || data.expires <= now || data.expires - data.issued > 31 * 86400
    || data.entries.length > 96) throw new Error("内核清单类型、有效期或修订号无效");
  const seen = new Set<string>();
  const recommendations = new Set<string>();
  for (const entry of data.entries) {
    const key = `${entry.vendor}@${entry.version}`;
    if (!builtinAcpVendors.some(vendor => vendor === entry.vendor) || seen.has(key)
      || !version.test(entry.version) || entry.version.length > 40
      || (entry.vendor === "dsh" && entry.version.includes("-") && !entry.version.includes("-rc."))
      || !["verified", "partial", "blocked"].includes(entry.level)
      || (entry.minimumClient !== undefined && !version.test(entry.minimumClient))
      || (entry.reason !== undefined && (!entry.reason.trim() || Buffer.byteLength(entry.reason) > 512 || /\p{Cc}/u.test(entry.reason)))
      || (entry.level !== "verified" && !entry.reason)
      || (entry.disabled.length && entry.level !== "partial")
      || new Set(entry.disabled).size !== entry.disabled.length
      || entry.disabled.some(name => !["fork", "steering", "usage"].includes(name))
      || (entry.recommended && (entry.level !== "verified" || recommendations.has(entry.vendor)))) {
      throw new Error(`内核兼容条目无效或重复，条目序号 ${seen.size + 1}`);
    }
    seen.add(key);
    if (entry.recommended) recommendations.add(entry.vendor);
  }
}

const document = clientSchemas.kernelManifest.parse(JSON.parse(readFileSync(pathFrom("CODA_KERNEL_MANIFEST"), "utf8")));
validate(document);
const output = pathFrom("CODA_KERNEL_OUTPUT");
const privateKey = loadSigningKey();
const signed = JSON.stringify(signPayload(document, privateKey));
if (Buffer.byteLength(signed) > 16 * 1024 || !verifySignedPayload(signed, privateKey)) {
  throw new Error("清单超过 16 KiB 或签名无效");
}
mkdirSync(output, { recursive: true });
writeAtomicSync(join(output, "kernelCompatibility.sig.json"), signed, { mode: 0o644, exclusive: true });
console.log(`已构建第 ${document.revision} 版内核兼容清单，共 ${document.entries.length} 项`);
