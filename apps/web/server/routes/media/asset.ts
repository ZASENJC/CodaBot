import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { z } from "zod";
import { asset } from "../../media";

export default Router().post("/", validateFields({ requestId: z.uuid(), index: z.number().int().nonnegative() }), async (req, res) => {
  await asset(res.locals.session, req.body.requestId, req.body.index, res);
});
