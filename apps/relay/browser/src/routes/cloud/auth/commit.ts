import { Router } from "express";
import { z } from "zod";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";
import { runtimeFor } from "@/runtime";

const schema = z.strictObject({
  ticket: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
  loginNonce: z.string().regex(/^[A-Za-z0-9_-]{43}$/),
});

export default Router().post("/", validateFields(schema.shape), async (req, res) => {
  const runtime = runtimeFor(req);
  const { ticket, loginNonce } = schema.parse(req.body);
  const result = await runtime.identity.commitCallback(ticket, loginNonce);
  res.json(success(runtime.http.replyLogin(res, result)));
});
