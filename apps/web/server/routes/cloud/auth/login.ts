import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { z } from "zod";
import { success } from "@coda/server-kit/response";
import { begin } from "../../../auth";

export default Router().post("/", validateFields({ tenant: z.enum(["coda", "siteA", "siteB"]) }), async (req, res) => {
  res.json(success(await begin(req.body.tenant, res)));
});
