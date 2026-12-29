import { z } from "zod";

export const relayDeviceSchema = z.object({
  id: z.uuid(),
  name: z.string().min(1).max(120),
  appVersion: z.string().max(64),
  online: z.boolean(),
  enabled: z.boolean(),
  primary: z.boolean(),
  primaryDirectory: z.string().max(4096),
  lanAddresses: z.array(z.string().max(128)).max(16),
  lanCertificate: z.string().max(8192).optional(),
  lastSeenAt: z.number(),
});

export type RelayDevice = z.infer<typeof relayDeviceSchema>;
