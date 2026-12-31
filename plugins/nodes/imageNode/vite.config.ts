import { createNodeConfig } from "@coda/nodes-scaffold";

export default createNodeConfig({
  name: "imageNode",
  displayName: "图片",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/CodaBot",
  environments: ["desktop", "web"],
}, import.meta.url);
