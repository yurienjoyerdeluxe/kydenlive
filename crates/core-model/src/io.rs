use std::fs;
use std::path::Path;
use crate::error::ModelError;
use crate::project::Project;

pub fn save_project_json(project: &Project, path: &Path) -> Result<(), ModelError> {
    let data = serde_json::to_string_pretty(project).map_err(|e| ModelError::Io(e.to_string()))?;
    fs::write(path, data).map_err(|e| ModelError::Io(e.to_string()))
}

pub fn load_project_json(path: &Path) -> Result<Project, ModelError> {
    let data = fs::read_to_string(path).map_err(|e| ModelError::Io(e.to_string()))?;
    let project: Project = serde_json::from_str(&data).map_err(|e| ModelError::Io(e.to_string()))?;
    if project.schema_version > crate::SCHEMA_VERSION {
        return Err(ModelError::Io(format!("Unsupported schema version {}", project.schema_version)));
    }
    Ok(project)
}
