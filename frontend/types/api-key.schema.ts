import { displayNameSchema } from "@/lib/display-name";
import { grantSchema } from "@/types/grant.schema";
import { z } from "zod";

export const createApiKeySchema = z.object({
  name: displayNameSchema("Name is required"),
  /** The project the key is scoped to; omitted for an instance-wide key. */
  projectId: z.string().optional(),
  permissions: grantSchema,
});

export type CreateApiKey = z.infer<typeof createApiKeySchema>;

export const updateApiKeySchema = z.object({
  id: z.number().int(),
  /** Update through the admin route, which can reach other users' keys. */
  admin: z.boolean().optional(),
  name: displayNameSchema("Name is required"),
  permissions: grantSchema,
});

export type UpdateApiKey = z.infer<typeof updateApiKeySchema>;

export const deleteApiKeySchema = z.object({
  id: z.number().int(),
  /** Delete through the admin route, which can reach other users' keys. */
  admin: z.boolean().optional(),
});

export type DeleteApiKey = z.infer<typeof deleteApiKeySchema>;
