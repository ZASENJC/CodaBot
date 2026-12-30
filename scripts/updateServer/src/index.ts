import { mkdirSync } from "@coda/file";
import { join } from "node:path";
import { createApp } from "@/app";
import { storageDirectory } from "./storage";

const publicDir = join(storageDirectory(), "public");
mkdirSync(publicDir, { recursive: true });
const app = createApp(publicDir);
const host = "127.0.0.1";
const port = 8091;
app.listen(port, host, () => {
  console.log(`更新服务器：http://${host}:${port}/`);
  console.log(`静态更新目录：${publicDir}`);
});
