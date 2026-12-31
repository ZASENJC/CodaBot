import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "audioNode",
  displayName: "音频",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/CodaBot",
  environments: ["desktop", "web"],
}, import.meta.url);
