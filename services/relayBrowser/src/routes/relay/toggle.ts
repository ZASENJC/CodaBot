import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";
import { runtimeFor, sessionFor } from "@/runtime";

const schema = z.strictObject({ deviceId: z.uuid(), enabled: z.boolean() });

// 线上 Web 打开或关闭某台电脑的接力：经中继服务转给电脑切换，电脑须在线；关闭后不再接受新的接力请求。
export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const input = schema.parse(req.body);
  res.json(success(await runtimeFor(req).relay.setEnabled(sessionFor(req).credentials.accessToken, input.deviceId, input.enabled)));
});
