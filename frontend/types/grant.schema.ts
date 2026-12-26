import { z } from "zod";

const bits = z.number().int().min(0);

export const grantSchema = z
  .object({ project: bits, server: bits, database: bits, admin: bits })
  .refine(
    (grant) => grant.project + grant.server + grant.database + grant.admin > 0,
    { message: "Select at least one permission" },
  );
