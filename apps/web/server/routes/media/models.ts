import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { catalog } from "../../catalog";

export default Router().get("/", async (_req, res) => {
  const entries = await catalog(res.locals.session);
  res.json(success(entries.map(item => item.view)));
});
