import type { Express } from "express";

import route1 from "./routes/cloud/auth/callback";
import route2 from "./routes/cloud/auth/login";
import route3 from "./routes/cloud/auth/logout";
import route4 from "./routes/cloud/auth/me";
import route5 from "./routes/cloud/auth/sites";
import route6 from "./routes/handoff/create";
import route7 from "./routes/handoff/package";
import route8 from "./routes/handoff/part";
import route9 from "./routes/handoff/wait";
import route10 from "./routes/media/asset";
import route11 from "./routes/media/generate";
import route12 from "./routes/media/models";
import route13 from "./routes/media/status";

export default (app: Express) => {
  app.use("/api/cloud/auth/callback", route1);
  app.use("/api/cloud/auth/login", route2);
  app.use("/api/cloud/auth/logout", route3);
  app.use("/api/cloud/auth/me", route4);
  app.use("/api/cloud/auth/sites", route5);
  app.use("/api/handoff/create", route6);
  app.use("/api/handoff/package", route7);
  app.use("/api/handoff/part", route8);
  app.use("/api/handoff/wait", route9);
  app.use("/api/media/asset", route10);
  app.use("/api/media/generate", route11);
  app.use("/api/media/models", route12);
  app.use("/api/media/status", route13);
};
