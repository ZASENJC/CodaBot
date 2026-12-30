import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";
import { z } from "zod";
import { wait } from "../../handoff";

export default Router().post("/", validateFields({ ticket: z.string().length(43) }), async (req, res) => {
  const state = await wait(res.locals.session, req.body.ticket, res);
  if (!res.closed) res.json(success(state));
});
