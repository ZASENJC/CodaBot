import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { z } from "zod";
import { download } from "../../handoff";

export default Router().get("/", validateFields({ ticket: z.string().length(43) }, "query"), async (req, res) => {
  await download(String(req.query.ticket), res);
});
