import { Router } from "express";
import { success } from "@coda/server-kit/response";
import { current } from "../../../auth";

export default Router().get("/", async (req, res) => {
  res.json(success(await current(req)));
});
