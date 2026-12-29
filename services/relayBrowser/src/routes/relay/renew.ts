import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";
import { runtimeFor } from "@/runtime";

const schema = z.strictObject({ ticket: z.string().min(16).max(4096) });

// 中继服务换取或续签浏览器票据：票据里的工作台会话每次都实时核验，会话失效或账号变化时拒绝。
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  res.json(success(await runtimeFor(req).relay.renew(schema.parse(req.body).ticket)));
});
