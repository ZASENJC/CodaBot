import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { z } from "zod";
import { success } from "@coda/server-kit/response";
import { status } from "../../media";

export default Router().post("/", validateFields({ requestId: z.uuid(), recover: z.boolean().optional() }), async (req, res) => {
  res.json(success(await status(res.locals.session, req.body.requestId, req.body.recover)));
});
