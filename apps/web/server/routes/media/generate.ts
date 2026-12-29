import { Router } from "express";
import { validateFields } from "@coda/server-kit/middleware";
import { success } from "@coda/server-kit/response";
import { generate, submission } from "../../media";

export default Router().post("/", validateFields(submission), async (req, res) => {
  res.status(202).json(success(await generate(res.locals.session, req.body)));
});
