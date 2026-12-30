import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { logout, requireAccount } from "../../../auth";

export default Router().post("/", requireAccount, async (req, res) => {
  await logout(req, res);
  res.json(success());
});
