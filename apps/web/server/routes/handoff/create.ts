import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { requireAccount } from "../../auth";
import { create } from "../../handoff";

export default Router().post("/", requireAccount, (_req, res) => {
  res.json(success(create(res.locals.session)));
});
