import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { sites } from "../../../auth";

export default Router().get("/", async (_req, res) => {
  res.json(success(await sites()));
});
