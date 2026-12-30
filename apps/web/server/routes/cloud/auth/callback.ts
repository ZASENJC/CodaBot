import { Router } from "express";
import { callback } from "../../../auth";

export default Router().get("/", async (req, res) => {
  try {
    await callback(req, res);
    res.redirect(303, "/#signedIn");
  } catch {
    res.redirect(303, "/#loginFailed");
  }
});
