use zelus::error::define_error;
use zelus::{define_path_variable, define_query_variable};

pub(crate) mod admin;
pub(crate) mod analysis;
pub(crate) mod api_key;
pub(crate) mod auth;
pub(crate) mod backup;
pub(crate) mod database;
pub(crate) mod database_backup;
pub(crate) mod domain;
pub(crate) mod file;
pub(crate) mod instance;
pub(crate) mod internal;
pub(crate) mod minecraft;
pub(crate) mod modpack;
pub(crate) mod profile;
pub(crate) mod project;
pub(crate) mod project_database;
pub(crate) mod resource;
pub(crate) mod route;
pub(crate) mod schedule;
pub(crate) mod server;
pub(crate) mod template;

define_error!(auth {
    invalid("Invalid authentication credentials" UNAUTHORIZED),
    failure("Authentication is failure" INTERNAL_SERVER_ERROR),
    unreachable("Authentication storage is unreachable" INTERNAL_SERVER_ERROR),
    permission_denied("You don't have the necessary permissions to perform this operation" FORBIDDEN),
});

define_error!(server {
    not_found("Server not found" NOT_FOUND),
    storage_not_found("The specified storage was not found" BAD_REQUEST),
    unavailable("Server is currently in use" SERVICE_UNAVAILABLE),
    suspension_reason_required("Suspending a server requires a reason" BAD_REQUEST),
    not_suspended("The server is not suspended" BAD_REQUEST),
    config_invalid("The server config file is invalid" BAD_REQUEST),
    environment_unsupported("The server's template does not support custom environment variables" BAD_REQUEST),
    environment_invalid("An environment variable name or value is invalid, reserved or too long" BAD_REQUEST),
    env_file_invalid("The environment file must be a relative path inside the server directory" BAD_REQUEST)
});

define_error!(project {
    not_found("Project not found" NOT_FOUND),
    not_empty("Project still has servers or databases" BAD_REQUEST),
    slug_invalid("The slug must be 1-64 characters of lowercase letters, numbers or hyphens, and must not be reserved" BAD_REQUEST),
    name_invalid("The name must be 1-64 characters" BAD_REQUEST),
    expiry_invalid("The membership expiry must be in the future" BAD_REQUEST),
    owner_immutable("The project owner cannot be modified or removed" BAD_REQUEST),
    logo_url_untrusted("The logo URL is not hosted on a trusted URL" BAD_REQUEST),
    logo_invalid("The logo must be a PNG, JPEG, GIF or WebP image of at most 2 MiB" BAD_REQUEST),
    logo_upload_disabled("Logo uploads are disabled on this instance" FORBIDDEN),
    logo_storage_failure("The logo could not be stored" BAD_GATEWAY),
});

define_error!(user {
    not_found("User not found" NOT_FOUND),
    owns_project("User still owns projects" BAD_REQUEST),
    email_taken("Another user already uses this email" BAD_REQUEST),
    already_exists("Another user already uses this email or auth ID" BAD_REQUEST),
    username_invalid("The username must be 1-32 characters" BAD_REQUEST),
    email_invalid("The email must be a valid address of at most 255 characters" BAD_REQUEST),
    auth_id_invalid("The auth ID must be 1-255 characters" BAD_REQUEST),
});

define_error!(file {
    storage_unavailable("Storage is currently in use" SERVICE_UNAVAILABLE),
    not_found("The specified file was not found" NOT_FOUND),
    sandbox_violated("The specified file violates the sandbox" BAD_REQUEST),
    not_directory("The specified file is not a directory" BAD_REQUEST),
    already_exists("A file with the specified name already exists" BAD_REQUEST),
    is_directory("The specified file is a directory" BAD_REQUEST),
    quota_exceeded("The file exceeds the server's storage quota" BAD_REQUEST),
    compression_unsupported("The specified compression method is unsupported" BAD_REQUEST),
    unsupported_type("The specified file type is unsupported" BAD_REQUEST),
    content_invalid("The specified content is invalid" BAD_REQUEST),
    sources_empty("No files or directories were selected" BAD_REQUEST),
    mode_invalid("The specified file mode is invalid" BAD_REQUEST),
    owner_missing("Neither a user nor a group was specified" BAD_REQUEST),
});

define_error!(resource {
    invalid_payload("The resource payload is invalid" BAD_REQUEST),
    provider_unavailable("The resource provider is currently unavailable" SERVICE_UNAVAILABLE),
    provider_disabled("The resource provider is not configured on this instance" BAD_REQUEST),
    missing("The specified resource is missing" NOT_FOUND),
    provider_error("The resource provider returned an error" BAD_GATEWAY),
    wrong_template("The resource is not compatible with the server template" BAD_REQUEST),
    download_unavailable("The resource cannot be downloaded automatically" BAD_REQUEST),
    not_installed("The resource is not installed on this server" NOT_FOUND),
});

define_error!(modpack {
    not_confirmed("Installing a modpack rewrites server files and must be confirmed" BAD_REQUEST),
    already_running("A modpack installation is already running for this server" CONFLICT),
    server_running("The server must be stopped before a modpack can be installed" BAD_REQUEST),
});

define_error!(backup {
    storage_unavailable("Backup storage is currently in use" SERVICE_UNAVAILABLE),
    not_found("The specified backup was not found" NOT_FOUND),
    storage_not_found("The specified backup storage was not found" BAD_REQUEST),
    storage_incompatible("The selected backup storage is incompatible" BAD_REQUEST),
    no_suitable_storage_found("No suitable backup storage was found" BAD_REQUEST),
    compression_not_allowed("The selected backup compression is not allowed" BAD_REQUEST),
    limit_exceeded("The server backup limit has been reached" BAD_REQUEST),
    quota_exceeded("Restoring this backup would exceed storage quota" BAD_REQUEST),
});

define_error!(port {
    invalid("The specified port range is invalid" BAD_REQUEST),
    not_allocated("The specified port range is not allocated to the server" BAD_REQUEST),
    collision("The specified port range collides with another server's ports" BAD_REQUEST),
    in_use("The specified port range is still in use by a server" BAD_REQUEST),
    name_locked("Ports defined by the template cannot be renamed" BAD_REQUEST),
});

define_error!(route {
    not_found("The specified route was not found" NOT_FOUND),
    domain_not_found("The specified route domain was not found" NOT_FOUND),
    domain_exists("A route domain with this name already exists" BAD_REQUEST),
    domain_invalid("The specified route domain is invalid" BAD_REQUEST),
    domain_in_use("The route domain is still used by routes" BAD_REQUEST),
    domain_not_linked("The route domain is not linked to a Pangolin domain" BAD_REQUEST),
    domain_not_shared("The server has routes on a private domain the target project cannot use" BAD_REQUEST),
    domain_unverified("The domain's verification record was not found yet, DNS changes can take a while to propagate" BAD_REQUEST),
    domain_reserved("The domain overlaps a domain provided by this instance" BAD_REQUEST),
    domain_claimed("The domain has already been verified by another project" CONFLICT),
    domain_limit_exceeded("The project's custom domain limit has been reached" BAD_REQUEST),
    subdomain_invalid("The specified subdomain is invalid" BAD_REQUEST),
    subdomain_taken("The specified subdomain is already taken" BAD_REQUEST),
    subdomain_too_short("The specified subdomain is too short" BAD_REQUEST),
    port_has_route("The selected port already has a route" BAD_REQUEST),
    port_cooldown("The selected port had a route removed recently, try again later" TOO_MANY_REQUESTS),
    port_invalid("The selected port does not belong to this server" BAD_REQUEST),
    service_invalid("The port's name cannot be used as an SRV service name" BAD_REQUEST),
    zone_not_found("No Cloudflare zone carries the route domain" BAD_REQUEST),
    https_unavailable("HTTPS is not available for the selected domain" BAD_REQUEST),
    kind_unavailable("Routes of this kind are not configured on this instance" BAD_REQUEST),
    backend_unavailable("The route backend is currently unavailable" SERVICE_UNAVAILABLE),
    backend_error("The route backend rejected the request" BAD_GATEWAY),
});

define_error!(schedule {
    not_found("The specified schedule was not found" NOT_FOUND),
    name_invalid("The schedule name must be 1-64 characters" BAD_REQUEST),
    cron_invalid("The cron expression is invalid" BAD_REQUEST),
    timezone_invalid("The timezone is not a known IANA timezone" BAD_REQUEST),
    tasks_invalid("A schedule needs between 1 and 32 steps, each with a non-empty command" BAD_REQUEST),
    minecraft_unsupported("The server does not accept Minecraft commands" BAD_REQUEST),
    not_synchronized("The schedule is disabled and therefore not on the node" BAD_REQUEST),
    limit_exceeded("The server schedule limit has been reached" BAD_REQUEST),
    retention_invalid("A scheduled backup needs a retention policy that keeps within the server's backup limit" BAD_REQUEST),
});

define_error!(node {
    not_found("The specified node was not found" BAD_REQUEST),
    not_empty("Node still has servers assigned" BAD_REQUEST),
    failure("Node operation failed" BAD_GATEWAY),
    invalid_host("The specified SSH host is invalid" BAD_REQUEST),
    overallocation_invalid("The overallocation must be between 1 and 1000 percent" BAD_REQUEST),
});

define_error!(group {
    not_found("The specified group was not found" NOT_FOUND),
    not_on_node("The group is not assigned to that node" BAD_REQUEST),
    invalid_name("Group names must be 1-64 characters without control characters" BAD_REQUEST),
    already_exists("A group with this name already exists at this level" CONFLICT),
    limits_invalid("Group limits must be positive numbers" BAD_REQUEST),
    in_use("The group is still used by deploy configs" CONFLICT),
    too_deep("Groups can be nested at most 16 levels deep" BAD_REQUEST),
    has_subgroups("The group still has subgroups" CONFLICT),
    parent_not_on_node("The node has to be assigned to the parent group first" BAD_REQUEST),
    subgroups_on_node("The node has to be removed from the group's subgroups first" CONFLICT),
});

define_error!(deploy {
    config_not_found("The specified deploy config was not found" NOT_FOUND),
    name_invalid("Deploy config names must be 1-64 characters" BAD_REQUEST),
    name_taken("A deploy config with this name already exists" CONFLICT),
    resources_invalid("Deploy configs need a positive cpu, memory and process limit, and a non-negative swap limit" BAD_REQUEST),
    no_capacity("No node in the group has enough free capacity and ports for this config" CONFLICT),
});

define_error!(integrity {
    already_running("An integrity run is already in progress" CONFLICT),
});

define_error!(license {
    not_found("The specified license is not required by this server" NOT_FOUND),
    not_accepted("A license required by this server has not been accepted yet" BAD_REQUEST),
});

define_error!(api_key {
    not_found("API key not found" NOT_FOUND),
    permissions_exceeded("An API key cannot be granted permissions you do not hold yourself" BAD_REQUEST),
});

define_error!(input {
    name_invalid("The name must be 1-64 visible characters" BAD_REQUEST),
});

define_error!(db {
    failure("Database operation failed" INTERNAL_SERVER_ERROR),
});

define_error!(database {
    name_invalid("The name must be 1-63 ascii alphanumeric characters" BAD_REQUEST),
    name_taken("A database with this name already exists" CONFLICT),
    engine_starting("The database engine is still starting, try again shortly" SERVICE_UNAVAILABLE),
    limit_exceeded("The project database instance limit has been reached" BAD_REQUEST),
    type_unavailable("No database host can currently offer this database type" SERVICE_UNAVAILABLE),
    host_not_found("The specified database host was not found" NOT_FOUND),
    host_not_empty("The database host still has instances" BAD_REQUEST),
    instance_not_found("The specified database instance was not found" NOT_FOUND),
    user_not_found("The specified database user was not found" NOT_FOUND),
    agent_error("The database agent rejected the request" BAD_GATEWAY),
    not_found("The specified database was not found" NOT_FOUND),
    offline("The database instance must be running for this operation" CONFLICT),
    backup_unsupported("This database type does not support backups" BAD_REQUEST),
    backup_limit_exceeded("The database backup limit has been reached" BAD_REQUEST),
    backup_busy("A backup or restore is already running for this database" CONFLICT),
    backup_retention_invalid("Automatic backups need a retention policy that keeps between one backup and the database's backup limit" BAD_REQUEST),
});

define_error!(cache {
    failure("Cache operation failed" INTERNAL_SERVER_ERROR),
    unreachable("Cache is unreachable" SERVICE_UNAVAILABLE),
});

define_error!(os {
    failure("OS operation failed" INTERNAL_SERVER_ERROR), // For example, "random" function returns an error.
});

define_path_variable!(
    server_id "The server ID"
);

define_query_variable!(
    file "The file path"
);

define_query_variable!(
    search "Only include entries matching this case-insensitive search term"
);

define_query_variable!(
    sort "The column to sort by"
);

define_query_variable!(
    order "The sort direction, ascending by default"
);

define_path_variable!(
    license_id "The license ID"
);

define_path_variable!(
    port_id "The port ID"
);

define_path_variable!(
    schedule_id "The schedule ID"
);

define_path_variable!(
    project_id "The project ID"
);

define_path_variable!(
    route_id "The route ID"
);

define_path_variable!(
    domain_id "The route domain ID"
);

define_path_variable!(
    user_id "The user ID"
);

define_path_variable!(
    database_id "The database ID"
);

define_path_variable!(
    host_id "The database host ID"
);

define_path_variable!(
    instance_id "The database instance ID"
);

define_query_variable!(
    from "The name to rename from"
);

define_query_variable!(
    to "The name to rename to"
);

define_query_variable!(
    recursive "Whether the operation should be applied recursively"
);

define_query_variable!(
    compression "The compression method to use"
);

define_path_variable!(
    file_name "The file name"
);

define_path_variable!(
    backup_storage "The backup storage ID"
);

define_path_variable!(
    backup_id "The backup ID"
);

define_query_variable!(
    content "The symlink target path"
);

define_query_variable!(
    limit "The optional response size limit"
);

define_query_variable!(
    mode "The file mode as an unsigned integer"
);

define_query_variable!(
    uid "The owning user ID"
);

define_query_variable!(
    gid "The owning group ID"
);
