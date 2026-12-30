import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";
import { z } from "zod";
import { part } from "../../handoff";
import { reject } from "../../auth";

const query = { ticket: z.string().length(43), index: z.string().regex(/^\d{1,4}$/), last: z.enum(["true", "false"]) };

export default Router().post("/", validateFields(query, "query"), async (req, res) => {
  if (!Buffer.isBuffer(req.body)) reject(400, "缺少画布内容");
  const { ticket, index, last } = req.query as Record<keyof typeof query, string>;
  await part(res.locals.session, ticket, Number(index), last === "true", req.body);
  res.json(success());
});
