//! The XPipe connection types that Shellgate understands.

use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Store {
    Local,
    Ssh {
        host: String,
        port: Option<u16>,
        gateway: Option<String>,
        identity: Option<Identity>,
        additional_options: Option<String>,
    },
    SshConfig {
        config_file: Option<String>,
    },
    SshConfigHost {
        config: String,
        host_entry: HostEntry,
    },
    DockerCmd {
        host: String,
    },
    DockerContext {
        cmd: String,
        name: String,
    },
    Docker {
        context: String,
        container_name: String,
        /// The entry of the project, for those that XPipe added with it.
        compose_project: Option<String>,
    },
    DockerComposeProject {
        name: String,
    },
    WslCmd {
        host: String,
    },
    Wsl {
        host: String,
        distribution: String,
        identity: Option<Identity>,
    },
    ShellEnvironment {
        host: String,
        shell: Option<String>,
        elevated: Option<bool>,
        user: Option<Value>,
        commands: Option<Value>,
        scripts: Option<Value>,
    },
    K8sCmd {
        host: String,
    },
    K8sCluster {
        /// `None` is the `kubectl` of this PC.
        cmd: Option<String>,
        context_name: String,
        namespace_name: Option<String>,
        config_file: Option<String>,
    },
    K8sPod {
        cluster: String,
        pod_name: String,
    },
    AwsProfile {
        name: String,
        region: Option<String>,
        source_from_file: Option<bool>,
    },
    AwsEc2Group {
        parent: String,
    },
    AwsEc2Instance {
        parent: String,
        instance_id: String,
        use_ssm: Option<bool>,
        port: Option<u16>,
        gateway: Option<String>,
        identity: Option<Identity>,
        additional_options: Option<String>,
    },
    AwsS3Group {
        parent: String,
    },
    AwsS3Bucket {
        group: String,
        name: String,
    },
    LocalIdentity(Login),
    SyncedIdentity(Login),
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HostEntry {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Identity {
    Ref {
        r#ref: String,
    },
    InPlace {
        identity_store: Box<Store>,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Login {
    pub username: Option<String>,
    /// May be encrypted, like the password.
    pub ssh_identity: Option<Value>,
    pub password: Option<Value>,
}
