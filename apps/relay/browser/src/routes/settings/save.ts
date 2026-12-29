import { Router } from "express";
import { z } from "zod";
import { runtimeFor, sessionFor } from "@/runtime";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";

export default Router().put("/", validateFields({ settings: z.record(z.string(), z.json()) }), (req, res) => {
  const saved = runtimeFor(req).workbenchSettings.save(sessionFor(req), req.body.settings);
  const general = saved.general as { nodeMenu?: unknown } | undefined;
  res.json(success({ nodeMenu: general?.nodeMenu ?? null }, "设置已保存"));
});
