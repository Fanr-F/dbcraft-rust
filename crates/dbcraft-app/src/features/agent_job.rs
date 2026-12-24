//! SQL Server Agent 作业创建 / 修改的数据模型、校验与 T-SQL 生成。
//!
//! 本模块不依赖 egui，UI 仅负责把 `AgentJobDraft` 渲染成参考 SSMS 的六页
//! 对话框；所有规则（字段映射、校验、创建 / 更新脚本）都由这里统一生成，
//! 方便单测与在查询标签中复用脚本。

use std::time::{SystemTime, UNIX_EPOCH};

use dbcraft_core::{DbValue, QueryResult};

pub(crate) const DEFAULT_JOB_CATEGORY: &str = "[Uncategorized (Local)]";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum AgentJobPage {
    General,
    Steps,
    Schedules,
    Alerts,
    Notifications,
    Targets,
}

impl AgentJobPage {
    pub(crate) const ALL: [Self; 6] = [
        Self::General,
        Self::Steps,
        Self::Schedules,
        Self::Alerts,
        Self::Notifications,
        Self::Targets,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::General => "常规",
            Self::Steps => "步骤",
            Self::Schedules => "计划",
            Self::Alerts => "警报",
            Self::Notifications => "通知",
            Self::Targets => "目标",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentJobStepPage {
    General,
    Advanced,
}

pub(crate) const STEP_SUBSYSTEMS: [(&str, &str); 5] = [
    ("TSQL", "Transact-SQL (T-SQL)"),
    ("CmdExec", "操作系统 (CmdExec)"),
    ("PowerShell", "PowerShell"),
    ("SSIS", "SQL Server Integration Services"),
    ("SQLCMD", "SQLCMD"),
];

pub(crate) const STEP_ACTIONS: [(i64, &str); 4] = [
    (1, "退出作业并报告成功"),
    (2, "退出作业并报告失败"),
    (3, "转到下一步"),
    (4, "转到步骤"),
];

pub(crate) const SCHEDULE_FREQ_TYPES: [(i64, &str); 7] = [
    (1, "一次性"),
    (4, "每天"),
    (8, "每周"),
    (16, "每月"),
    (32, "每月相对"),
    (64, "SQL Server Agent 启动时"),
    (128, "CPU 空闲时"),
];

pub(crate) const SCHEDULE_SUBDAY_TYPES: [(i64, &str); 4] = [
    (1, "只在指定时间一次"),
    (2, "每隔秒"),
    (4, "每隔分钟"),
    (8, "每隔小时"),
];

pub(crate) const WEEKDAYS: [(i64, &str); 7] = [
    (1, "周日"),
    (2, "周一"),
    (4, "周二"),
    (8, "周三"),
    (16, "周四"),
    (32, "周五"),
    (64, "周六"),
];

pub(crate) const MONTH_RELATIVE_INTERVALS: [(i64, &str); 5] = [
    (1, "第一个"),
    (2, "第二个"),
    (4, "第三个"),
    (8, "第四个"),
    (16, "最后一个"),
];

pub(crate) const NOTIFY_LEVELS: [(i64, &str); 4] = [
    (0, "从不"),
    (1, "作业成功时"),
    (2, "作业失败时"),
    (3, "作业完成时"),
];

pub(crate) const DELETE_LEVELS: [(i64, &str); 4] = [
    (0, "从不"),
    (1, "作业成功时"),
    (2, "作业失败时"),
    (3, "作业完成时"),
];

pub(crate) fn step_action_label(action: i64) -> String {
    STEP_ACTIONS
        .iter()
        .find(|(value, _)| *value == action)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| format!("未知动作 ({action})"))
}

pub(crate) fn subsystem_label(subsystem: &str) -> String {
    STEP_SUBSYSTEMS
        .iter()
        .find(|(value, _)| value.eq_ignore_ascii_case(subsystem.trim()))
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| subsystem.to_string())
}

pub(crate) fn schedule_freq_label(freq_type: i64) -> String {
    SCHEDULE_FREQ_TYPES
        .iter()
        .find(|(value, _)| *value == freq_type)
        .map(|(_, label)| (*label).to_string())
        .unwrap_or_else(|| format!("未知频率 ({freq_type})"))
}

pub(crate) fn month_relative_target_label(freq_interval: i64) -> String {
    match freq_interval {
        1..=7 => WEEKDAYS[(freq_interval - 1) as usize].1.to_string(),
        8 => "日".to_string(),
        9 => "工作日".to_string(),
        10 => "周末".to_string(),
        other => format!("值 {other}"),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentJobValidationError {
    pub page: AgentJobPage,
    pub message: String,
}

impl AgentJobValidationError {
    fn new(page: AgentJobPage, message: impl Into<String>) -> Self {
        Self {
            page,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for AgentJobValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentJobAlert {
    pub name: String,
    pub severity: i64,
    pub message_id: i64,
}

impl AgentJobAlert {
    pub(crate) fn summary(&self) -> String {
        format!(
            "{} · 严重性 {} · 消息 {}",
            self.name, self.severity, self.message_id
        )
    }
}

/// 编辑已有作业时带上的原始标识，用于解析 `@jobId` 与差异删除步骤 / 计划 / 目标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentJobOriginal {
    pub name: String,
    pub step_ids: Vec<i64>,
    pub schedule_names: Vec<String>,
    pub targets: Vec<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct AgentJobStepDraft {
    pub step_id: i64,
    pub name: String,
    pub subsystem: String,
    pub command: String,
    pub database_name: String,
    pub database_user_name: String,
    pub proxy_name: String,
    pub additional_parameters: String,
    pub cmdexec_success_code: i64,
    pub on_success_action: i64,
    pub on_success_step_id: i64,
    pub on_fail_action: i64,
    pub on_fail_step_id: i64,
    pub retry_attempts: i64,
    pub retry_interval: i64,
    pub os_run_priority: i64,
    pub output_file_name: String,
    pub flags: i64,
}

impl AgentJobStepDraft {
    fn new(step_id: i64, name: String) -> Self {
        Self {
            step_id,
            name,
            subsystem: "TSQL".into(),
            command: String::new(),
            database_name: "master".into(),
            database_user_name: String::new(),
            proxy_name: String::new(),
            additional_parameters: String::new(),
            cmdexec_success_code: 0,
            on_success_action: 1,
            on_success_step_id: 0,
            on_fail_action: 2,
            on_fail_step_id: 0,
            retry_attempts: 0,
            retry_interval: 0,
            os_run_priority: 0,
            output_file_name: String::new(),
            flags: 0,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AgentJobScheduleDraft {
    pub name: String,
    pub enabled: bool,
    pub freq_type: i64,
    pub freq_interval: i64,
    pub freq_subday_type: i64,
    pub freq_subday_interval: i64,
    pub freq_relative_interval: i64,
    pub freq_recurrence_factor: i64,
    pub active_start_date: String,
    pub active_end_date: String,
    pub active_start_time: String,
    pub active_end_time: String,
}

impl AgentJobScheduleDraft {
    fn new(name: String) -> Self {
        Self {
            name,
            enabled: true,
            freq_type: 4,
            freq_interval: 1,
            freq_subday_type: 1,
            freq_subday_interval: 0,
            freq_relative_interval: 0,
            freq_recurrence_factor: 0,
            active_start_date: today_yyyymmdd(),
            active_end_date: "99991231".into(),
            active_start_time: "000000".into(),
            active_end_time: "235959".into(),
        }
    }

    /// SSMS 的 Schedule type：一次性（One time）或重复执行（Recurring）。
    pub(crate) fn is_one_time(&self) -> bool {
        self.freq_type == 1
    }

    pub(crate) fn set_one_time(&mut self, one_time: bool) {
        if one_time {
            if self.freq_type != 1 {
                self.set_freq_type(1);
            }
        } else if self.freq_type == 1 {
            self.set_freq_type(4);
        }
    }

    /// 切换计划类型时把无关字段整理成 SSMS 可接受的默认值。
    pub(crate) fn set_freq_type(&mut self, freq_type: i64) {
        self.freq_type = freq_type;
        match freq_type {
            4 => {
                if self.freq_interval < 1 || self.freq_interval > 365 {
                    self.freq_interval = 1;
                }
                self.freq_relative_interval = 0;
                self.freq_recurrence_factor = 0;
            }
            8 => {
                if self.freq_interval <= 0 || self.freq_interval > 127 {
                    self.freq_interval = 1;
                }
                if self.freq_recurrence_factor < 1 {
                    self.freq_recurrence_factor = 1;
                }
                self.freq_relative_interval = 0;
            }
            16 => {
                if self.freq_interval < 1 || self.freq_interval > 31 {
                    self.freq_interval = 1;
                }
                if self.freq_recurrence_factor < 1 {
                    self.freq_recurrence_factor = 1;
                }
                self.freq_relative_interval = 0;
            }
            32 => {
                if !(1..=10).contains(&self.freq_interval) {
                    self.freq_interval = 8;
                }
                if !MONTH_RELATIVE_INTERVALS
                    .iter()
                    .any(|(value, _)| *value == self.freq_relative_interval)
                {
                    self.freq_relative_interval = 1;
                }
                if self.freq_recurrence_factor < 1 {
                    self.freq_recurrence_factor = 1;
                }
            }
            1 | 64 | 128 => {
                self.freq_subday_type = 1;
                self.freq_subday_interval = 0;
                self.freq_relative_interval = 0;
                self.freq_recurrence_factor = 0;
                if freq_type == 1 {
                    if self.freq_interval < 0 {
                        self.freq_interval = 0;
                    }
                } else {
                    self.freq_interval = 0;
                }
            }
            _ => {}
        }
        if freq_type != 4 && freq_type != 8 && freq_type != 16 && freq_type != 32 {
            // 保持每日频率字段一致（一次性 / 启动 / 空闲不使用 subday）。
            self.freq_subday_type = 1;
            self.freq_subday_interval = 0;
        }
    }

    pub(crate) fn summary(&self) -> String {
        let mut summary = match self.freq_type {
            1 => format!(
                "一次性 {} {}",
                display_date(&self.active_start_date),
                display_time(&self.active_start_time)
            ),
            4 => {
                let prefix = if self.freq_interval > 1 {
                    format!("每 {} 天", self.freq_interval)
                } else {
                    "每天".to_string()
                };
                self.with_subday(prefix)
            }
            8 => {
                let days: Vec<&str> = WEEKDAYS
                    .iter()
                    .filter(|(bit, _)| self.freq_interval & bit != 0)
                    .map(|(_, label)| *label)
                    .collect();
                let days = if days.is_empty() {
                    "（未选择星期）".to_string()
                } else {
                    days.join("、")
                };
                let prefix = if self.freq_recurrence_factor > 1 {
                    format!("每 {} 周", self.freq_recurrence_factor)
                } else {
                    "每周".to_string()
                };
                self.with_subday(format!("{prefix} {days}"))
            }
            16 => {
                let prefix = if self.freq_recurrence_factor > 1 {
                    format!("每 {} 月", self.freq_recurrence_factor)
                } else {
                    "每月".to_string()
                };
                self.with_subday(format!("{prefix} {} 日", self.freq_interval))
            }
            32 => {
                let prefix = if self.freq_recurrence_factor > 1 {
                    format!("每 {} 月", self.freq_recurrence_factor)
                } else {
                    "每月".to_string()
                };
                let relative = MONTH_RELATIVE_INTERVALS
                    .iter()
                    .find(|(value, _)| *value == self.freq_relative_interval)
                    .map(|(_, label)| *label)
                    .unwrap_or("第一个");
                self.with_subday(format!(
                    "{prefix}{relative}{}",
                    month_relative_target_label(self.freq_interval)
                ))
            }
            64 => "SQL Server Agent 启动时".to_string(),
            128 => "CPU 空闲时".to_string(),
            other => format!("未知频率 ({other})"),
        };
        summary.push_str(&format!(
            " · {} ~ {}",
            display_date(&self.active_start_date),
            display_date(&self.active_end_date)
        ));
        summary
    }

    fn with_subday(&self, prefix: String) -> String {
        match self.freq_subday_type {
            2 if self.freq_subday_interval > 0 => {
                format!("{prefix}，每 {} 秒", self.freq_subday_interval)
            }
            4 if self.freq_subday_interval > 0 => {
                format!("{prefix}，每 {} 分钟", self.freq_subday_interval)
            }
            8 if self.freq_subday_interval > 0 => {
                format!("{prefix}，每 {} 小时", self.freq_subday_interval)
            }
            _ => format!("{prefix} {}", display_time(&self.active_start_time)),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AgentJobDraft {
    pub connection_id: u64,
    pub original: Option<AgentJobOriginal>,
    pub page: AgentJobPage,
    pub name: String,
    pub enabled: bool,
    pub description: String,
    pub category: String,
    pub owner_login: String,
    pub start_step_id: i64,
    pub steps: Vec<AgentJobStepDraft>,
    pub schedules: Vec<AgentJobScheduleDraft>,
    pub alerts: Vec<AgentJobAlert>,
    pub notify_level_eventlog: i64,
    pub notify_level_email: i64,
    pub notify_level_netsend: i64,
    pub notify_level_page: i64,
    pub delete_level: i64,
    pub notify_email_operator: String,
    pub notify_netsend_operator: String,
    pub notify_page_operator: String,
    pub multi_server: bool,
    pub targets: Vec<String>,
}

impl AgentJobDraft {
    pub(crate) fn new(connection_id: u64) -> Self {
        Self {
            connection_id,
            original: None,
            page: AgentJobPage::General,
            name: String::new(),
            enabled: true,
            description: String::new(),
            category: DEFAULT_JOB_CATEGORY.into(),
            owner_login: String::new(),
            start_step_id: 0,
            steps: Vec::new(),
            schedules: Vec::new(),
            alerts: Vec::new(),
            notify_level_eventlog: 2,
            notify_level_email: 0,
            notify_level_netsend: 0,
            notify_level_page: 0,
            delete_level: 0,
            notify_email_operator: String::new(),
            notify_netsend_operator: String::new(),
            notify_page_operator: String::new(),
            multi_server: false,
            targets: vec!["(local)".into()],
        }
    }

    pub(crate) fn is_edit(&self) -> bool {
        self.original.is_some()
    }

    fn normalized_category(&self) -> &str {
        let category = self.category.trim();
        if category.is_empty() {
            DEFAULT_JOB_CATEGORY
        } else {
            category
        }
    }

    fn normalized_targets(&self) -> Vec<String> {
        if self.multi_server {
            normalized_target_list(&self.targets)
        } else {
            vec!["(local)".to_string()]
        }
    }

    fn next_step_id(&self) -> i64 {
        self.steps
            .iter()
            .map(|step| step.step_id)
            .max()
            .unwrap_or(0)
            + 1
    }

    fn unique_step_name(&self) -> String {
        let mut number = 1;
        loop {
            let candidate = format!("步骤 {number}");
            if !self
                .steps
                .iter()
                .any(|step| step.name.trim().eq_ignore_ascii_case(&candidate))
            {
                return candidate;
            }
            number += 1;
        }
    }

    fn next_schedule_name(&self) -> String {
        let mut number = 1;
        loop {
            let candidate = format!("计划 {number}");
            if !self
                .schedules
                .iter()
                .any(|schedule| schedule.name.trim().eq_ignore_ascii_case(&candidate))
            {
                return candidate;
            }
            number += 1;
        }
    }

    pub(crate) fn add_step(&mut self) -> usize {
        let step_id = self.next_step_id();
        let name = self.unique_step_name();
        self.steps.push(AgentJobStepDraft::new(step_id, name));
        if self.start_step_id == 0 {
            self.start_step_id = step_id;
        }
        self.steps.len() - 1
    }

    /// 删除步骤并返回建议的新选中下标；同时修正起始步骤。
    pub(crate) fn remove_step(&mut self, index: usize) -> Option<usize> {
        if index >= self.steps.len() {
            return None;
        }
        let removed_id = self.steps.remove(index).step_id;
        if self.start_step_id == removed_id || self.start_step_id == 0 {
            self.start_step_id = self.steps.first().map(|step| step.step_id).unwrap_or(0);
        }
        if self.steps.is_empty() {
            self.start_step_id = 0;
            None
        } else {
            Some(index.min(self.steps.len() - 1))
        }
    }

    /// 上移步骤并返回新的选中下标；上移后步骤 ID 重新编号为 1..N。
    pub(crate) fn move_step_up(&mut self, index: usize) -> Option<usize> {
        if index == 0 || index >= self.steps.len() {
            return None;
        }
        self.steps.swap(index, index - 1);
        self.renumber_steps();
        Some(index - 1)
    }

    /// 下移步骤并返回新的选中下标；下移后步骤 ID 重新编号为 1..N。
    pub(crate) fn move_step_down(&mut self, index: usize) -> Option<usize> {
        if index + 1 >= self.steps.len() {
            return None;
        }
        self.steps.swap(index, index + 1);
        self.renumber_steps();
        Some(index + 1)
    }

    /// 步骤顺序变化后把 step_id 连续编号为 1..N，并同步起始步骤与「转到步骤」引用。
    fn renumber_steps(&mut self) {
        let old_ids: Vec<i64> = self.steps.iter().map(|step| step.step_id).collect();
        let map_id = |old: i64| -> Option<i64> {
            old_ids
                .iter()
                .position(|id| *id == old)
                .map(|index| index as i64 + 1)
        };
        if let Some(mapped) = map_id(self.start_step_id) {
            self.start_step_id = mapped;
        }
        for (index, step) in self.steps.iter_mut().enumerate() {
            let old_success = if step.on_success_action == 4 {
                map_id(step.on_success_step_id).unwrap_or(0)
            } else {
                step.on_success_step_id
            };
            let old_fail = if step.on_fail_action == 4 {
                map_id(step.on_fail_step_id).unwrap_or(0)
            } else {
                step.on_fail_step_id
            };
            step.on_success_step_id = old_success;
            step.on_fail_step_id = old_fail;
            step.step_id = index as i64 + 1;
        }
    }

    pub(crate) fn add_schedule(&mut self) -> usize {
        let name = self.next_schedule_name();
        self.schedules.push(AgentJobScheduleDraft::new(name));
        self.schedules.len() - 1
    }

    pub(crate) fn remove_schedule(&mut self, index: usize) -> Option<usize> {
        if index >= self.schedules.len() {
            return None;
        }
        self.schedules.remove(index);
        if self.schedules.is_empty() {
            None
        } else {
            Some(index.min(self.schedules.len() - 1))
        }
    }

    pub(crate) fn validate(&self) -> Result<(), AgentJobValidationError> {
        if self.name.trim().is_empty() {
            return Err(AgentJobValidationError::new(
                AgentJobPage::General,
                "作业名称不能为空。",
            ));
        }
        self.validate_steps()?;
        self.validate_schedules()?;
        self.validate_notifications()?;
        self.validate_targets()
    }

    fn validate_steps(&self) -> Result<(), AgentJobValidationError> {
        let mut names: Vec<String> = Vec::new();
        let mut ids: Vec<i64> = Vec::new();
        for step in &self.steps {
            let name = step.name.trim();
            if name.is_empty() {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    "步骤名称不能为空。",
                ));
            }
            let key = name.to_lowercase();
            if names.contains(&key) {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤名称「{name}」重复。"),
                ));
            }
            names.push(key);
            if step.step_id <= 0 {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    "步骤 ID 必须大于 0。",
                ));
            }
            if ids.contains(&step.step_id) {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤 ID {} 重复。", step.step_id),
                ));
            }
            ids.push(step.step_id);
            if step.command.trim().is_empty() {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤「{name}」缺少命令。"),
                ));
            }
            if !STEP_ACTIONS
                .iter()
                .any(|(value, _)| *value == step.on_success_action)
            {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤「{name}」的成功时操作无效。"),
                ));
            }
            if !STEP_ACTIONS
                .iter()
                .any(|(value, _)| *value == step.on_fail_action)
            {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤「{name}」的失败时操作无效。"),
                ));
            }
            if step.on_success_action == 4 {
                if step.on_success_step_id == step.step_id {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Steps,
                        format!("步骤「{name}」的成功跳转目标不能指向自身。"),
                    ));
                }
                if !self
                    .steps
                    .iter()
                    .any(|candidate| candidate.step_id == step.on_success_step_id)
                {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Steps,
                        format!("步骤「{name}」的成功跳转目标无效。"),
                    ));
                }
            }
            if step.on_fail_action == 4 {
                if step.on_fail_step_id == step.step_id {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Steps,
                        format!("步骤「{name}」的失败跳转目标不能指向自身。"),
                    ));
                }
                if !self
                    .steps
                    .iter()
                    .any(|candidate| candidate.step_id == step.on_fail_step_id)
                {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Steps,
                        format!("步骤「{name}」的失败跳转目标无效。"),
                    ));
                }
            }
            if step.retry_attempts < 0 {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤「{name}」的重试次数不能小于 0。"),
                ));
            }
            if step.retry_interval < 0 {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤「{name}」的重试间隔不能小于 0。"),
                ));
            }
            if !(-20..=20).contains(&step.os_run_priority) {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Steps,
                    format!("步骤「{name}」的操作系统运行优先级必须在 -20 到 20 之间。"),
                ));
            }
        }
        if !self.steps.is_empty()
            && !self
                .steps
                .iter()
                .any(|step| step.step_id == self.start_step_id)
        {
            return Err(AgentJobValidationError::new(
                AgentJobPage::Steps,
                "起始步骤无效。",
            ));
        }
        Ok(())
    }

    fn validate_schedules(&self) -> Result<(), AgentJobValidationError> {
        let mut names: Vec<String> = Vec::new();
        for schedule in &self.schedules {
            let name = schedule.name.trim();
            if name.is_empty() {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    "计划名称不能为空。",
                ));
            }
            let key = name.to_lowercase();
            if names.contains(&key) {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划名称「{name}」重复。"),
                ));
            }
            names.push(key);
            if !SCHEDULE_FREQ_TYPES
                .iter()
                .any(|(value, _)| *value == schedule.freq_type)
            {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划「{name}」的类型无效。"),
                ));
            }
            let start_date = parse_schedule_date(&schedule.active_start_date).map_err(|_| {
                AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划「{name}」的开始日期必须是合法的 YYYYMMDD。"),
                )
            })?;
            let end_date = parse_schedule_date(&schedule.active_end_date).map_err(|_| {
                AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划「{name}」的结束日期必须是合法的 YYYYMMDD。"),
                )
            })?;
            let start_time = parse_schedule_time(&schedule.active_start_time).map_err(|_| {
                AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划「{name}」的开始时间必须是合法的 HHMMSS。"),
                )
            })?;
            let end_time = parse_schedule_time(&schedule.active_end_time).map_err(|_| {
                AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划「{name}」的结束时间必须是合法的 HHMMSS。"),
                )
            })?;
            if matches!(schedule.freq_type, 1 | 4 | 8 | 16 | 32)
                && (end_date < start_date || (end_date == start_date && end_time < start_time))
            {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Schedules,
                    format!("计划「{name}」的结束时间不能早于开始时间。"),
                ));
            }
            match schedule.freq_type {
                1 => {}
                4 => {
                    if !(1..=365).contains(&schedule.freq_interval) {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("计划「{name}」的每天间隔必须在 1 到 365 之间。"),
                        ));
                    }
                }
                8 => {
                    if schedule.freq_interval <= 0 || schedule.freq_interval & !127 != 0 {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("每周计划「{name}」至少选择一天。"),
                        ));
                    }
                    if schedule.freq_recurrence_factor < 1 {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("计划「{name}」的反复出现（周）必须大于等于 1。"),
                        ));
                    }
                }
                16 => {
                    if !(1..=31).contains(&schedule.freq_interval) {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("每月计划「{name}」的日期必须在 1 到 31 之间。"),
                        ));
                    }
                    if schedule.freq_recurrence_factor < 1 {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("计划「{name}」的反复出现（月）必须大于等于 1。"),
                        ));
                    }
                }
                32 => {
                    if !(1..=10).contains(&schedule.freq_interval) {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("每月相对计划「{name}」的星期 / 日期无效。"),
                        ));
                    }
                    if !MONTH_RELATIVE_INTERVALS
                        .iter()
                        .any(|(value, _)| *value == schedule.freq_relative_interval)
                    {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("每月相对计划「{name}」的相对间隔无效。"),
                        ));
                    }
                    if schedule.freq_recurrence_factor < 1 {
                        return Err(AgentJobValidationError::new(
                            AgentJobPage::Schedules,
                            format!("计划「{name}」的反复出现（月）必须大于等于 1。"),
                        ));
                    }
                }
                64 | 128 => {}
                _ => unreachable!(),
            }
            if matches!(schedule.freq_type, 4 | 8 | 16 | 32) {
                if !SCHEDULE_SUBDAY_TYPES
                    .iter()
                    .any(|(value, _)| *value == schedule.freq_subday_type)
                {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Schedules,
                        format!("每日频率「{name}」的类型无效。"),
                    ));
                }
                if schedule.freq_subday_type > 1 && schedule.freq_subday_interval < 1 {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Schedules,
                        format!("每日频率「{name}」的间隔必须大于等于 1。"),
                    ));
                }
                if schedule.freq_subday_type > 1 && end_time <= start_time {
                    return Err(AgentJobValidationError::new(
                        AgentJobPage::Schedules,
                        format!("计划「{name}」的每日频率结束时间必须晚于开始时间。"),
                    ));
                }
            }
        }
        Ok(())
    }

    fn validate_notifications(&self) -> Result<(), AgentJobValidationError> {
        for (label, value) in [
            ("事件日志", self.notify_level_eventlog),
            ("电子邮件", self.notify_level_email),
            ("网络发送", self.notify_level_netsend),
            ("寻呼", self.notify_level_page),
            ("自动删除", self.delete_level),
        ] {
            if !(0..=3).contains(&value) {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Notifications,
                    format!("{label}通知级别无效。"),
                ));
            }
        }
        if self.notify_level_email > 0 && self.notify_email_operator.trim().is_empty() {
            return Err(AgentJobValidationError::new(
                AgentJobPage::Notifications,
                "启用电子邮件通知时必须填写操作员名称。",
            ));
        }
        if self.notify_level_netsend > 0 && self.notify_netsend_operator.trim().is_empty() {
            return Err(AgentJobValidationError::new(
                AgentJobPage::Notifications,
                "启用网络发送通知时必须填写操作员名称。",
            ));
        }
        if self.notify_level_page > 0 && self.notify_page_operator.trim().is_empty() {
            return Err(AgentJobValidationError::new(
                AgentJobPage::Notifications,
                "启用寻呼通知时必须填写操作员名称。",
            ));
        }
        Ok(())
    }

    fn validate_targets(&self) -> Result<(), AgentJobValidationError> {
        if !self.multi_server {
            return Ok(());
        }
        let mut names: Vec<String> = Vec::new();
        let mut non_empty = 0;
        for target in &self.targets {
            let name = target.trim();
            if name.is_empty() {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Targets,
                    "目标服务器名称不能为空。",
                ));
            }
            non_empty += 1;
            let normalized = normalize_target(name);
            let key = normalized.to_lowercase();
            if names.contains(&key) {
                return Err(AgentJobValidationError::new(
                    AgentJobPage::Targets,
                    format!("目标服务器「{name}」重复。"),
                ));
            }
            names.push(key);
        }
        if non_empty == 0 {
            return Err(AgentJobValidationError::new(
                AgentJobPage::Targets,
                "请至少添加一个目标服务器。",
            ));
        }
        Ok(())
    }

    /// 生成 SSMS 风格 CREATE 脚本（用于新建窗口的预览 / 复制）。
    pub(crate) fn create_sql(&self) -> Result<String, AgentJobValidationError> {
        self.validate()?;
        let mut sql = String::new();
        sql.push_str("USE [msdb]\nGO\n\n");
        sql.push_str(&format!(
            "/****** Object:  Job [{}] ******/\n",
            self.name.trim()
        ));
        sql.push_str("BEGIN TRANSACTION\nDECLARE @ReturnCode INT\nSELECT @ReturnCode = 0\n");
        push_category_block(&mut sql, self.normalized_category());
        sql.push_str("DECLARE @jobId BINARY(16)\n");

        let category_literal = sql_n_string_literal(self.normalized_category());
        let mut job_params = vec![
            format!("@job_name={}", sql_n_string_literal(self.name.trim())),
            format!("@enabled={}", i64::from(self.enabled)),
            format!("@notify_level_eventlog={}", self.notify_level_eventlog),
            format!("@notify_level_email={}", self.notify_level_email),
            format!("@notify_level_netsend={}", self.notify_level_netsend),
            format!("@notify_level_page={}", self.notify_level_page),
            format!("@delete_level={}", self.delete_level),
            format!("@description={}", sql_n_string_literal(&self.description)),
            format!("@category_name={category_literal}"),
        ];
        if !self.owner_login.trim().is_empty() {
            job_params.push(format!(
                "@owner_login_name={}",
                sql_n_string_literal(self.owner_login.trim())
            ));
        }
        if self.notify_level_email > 0 && !self.notify_email_operator.trim().is_empty() {
            job_params.push(format!(
                "@notify_email_operator_name={}",
                sql_n_string_literal(self.notify_email_operator.trim())
            ));
        }
        if self.notify_level_netsend > 0 && !self.notify_netsend_operator.trim().is_empty() {
            job_params.push(format!(
                "@notify_netsend_operator_name={}",
                sql_n_string_literal(self.notify_netsend_operator.trim())
            ));
        }
        if self.notify_level_page > 0 && !self.notify_page_operator.trim().is_empty() {
            job_params.push(format!(
                "@notify_page_operator_name={}",
                sql_n_string_literal(self.notify_page_operator.trim())
            ));
        }
        job_params.push("@job_id = @jobId OUTPUT".into());
        sql.push_str(&format!(
            "EXEC @ReturnCode =  msdb.dbo.sp_add_job {} \n",
            job_params.join(", \n\t\t")
        ));
        push_exit_check(&mut sql);

        for step in &self.steps {
            push_step_add(&mut sql, step);
        }

        if !self.steps.is_empty() {
            sql.push_str(&format!(
                "EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = {} \n",
                self.start_step_id
            ));
            push_exit_check(&mut sql);
        }

        for schedule in &self.schedules {
            push_schedule_add(&mut sql, schedule);
        }

        for target in self.normalized_targets() {
            sql.push_str(&format!(
                "EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = {} \n",
                sql_n_string_literal(&target)
            ));
            push_exit_check(&mut sql);
        }

        push_script_end(&mut sql);
        Ok(sql)
    }

    /// 生成修改已有作业的事务脚本（用于编辑窗口的预览 / 保存）。
    pub(crate) fn update_sql(&self) -> Result<String, AgentJobValidationError> {
        self.validate()?;
        let Some(original) = &self.original else {
            return Err(AgentJobValidationError::new(
                AgentJobPage::General,
                "缺少原作业信息，无法生成更新脚本。",
            ));
        };
        let original_name = original.name.trim();
        let mut sql = String::new();
        sql.push_str("USE [msdb]\nGO\n\n");
        sql.push_str("BEGIN TRANSACTION\nDECLARE @ReturnCode INT\nSELECT @ReturnCode = 0\n");
        sql.push_str("DECLARE @jobId BINARY(16)\n");
        sql.push_str(&format!(
            "SELECT @jobId = job_id FROM msdb.dbo.sysjobs WHERE name = {}\n",
            sql_n_string_literal(original_name)
        ));
        sql.push_str("IF @jobId IS NULL\nBEGIN\n");
        sql.push_str(&format!(
            "    RAISERROR({}, 16, 1)\n",
            sql_n_string_literal(&format!("未找到作业「{original_name}」"))
        ));
        sql.push_str("    GOTO QuitWithRollback\nEND\n\n");

        push_category_block(&mut sql, self.normalized_category());

        let category_literal = sql_n_string_literal(self.normalized_category());
        let mut job_params = vec!["@job_id = @jobId".to_string()];
        if !self.name.trim().eq_ignore_ascii_case(original_name) {
            job_params.push(format!(
                "@new_name={}",
                sql_n_string_literal(self.name.trim())
            ));
        }
        job_params.extend([
            format!("@enabled={}", i64::from(self.enabled)),
            format!("@notify_level_eventlog={}", self.notify_level_eventlog),
            format!("@notify_level_email={}", self.notify_level_email),
            format!("@notify_level_netsend={}", self.notify_level_netsend),
            format!("@notify_level_page={}", self.notify_level_page),
            format!("@delete_level={}", self.delete_level),
            format!("@description={}", sql_n_string_literal(&self.description)),
            format!("@category_name={category_literal}"),
        ]);
        if !self.owner_login.trim().is_empty() {
            job_params.push(format!(
                "@owner_login_name={}",
                sql_n_string_literal(self.owner_login.trim())
            ));
        }
        if self.notify_level_email > 0 && !self.notify_email_operator.trim().is_empty() {
            job_params.push(format!(
                "@notify_email_operator_name={}",
                sql_n_string_literal(self.notify_email_operator.trim())
            ));
        }
        if self.notify_level_netsend > 0 && !self.notify_netsend_operator.trim().is_empty() {
            job_params.push(format!(
                "@notify_netsend_operator_name={}",
                sql_n_string_literal(self.notify_netsend_operator.trim())
            ));
        }
        if self.notify_level_page > 0 && !self.notify_page_operator.trim().is_empty() {
            job_params.push(format!(
                "@notify_page_operator_name={}",
                sql_n_string_literal(self.notify_page_operator.trim())
            ));
        }
        sql.push_str(&format!(
            "EXEC @ReturnCode = msdb.dbo.sp_update_job {} \n",
            job_params.join(", \n\t\t")
        ));
        push_exit_check(&mut sql);

        // 1) 新增步骤：不在原 step_ids 中。
        for step in &self.steps {
            if !original.step_ids.contains(&step.step_id) {
                push_step_add(&mut sql, step);
            }
        }
        // 2) 更新保留原 step_id 的步骤。
        for step in &self.steps {
            if original.step_ids.contains(&step.step_id) {
                push_step_update(&mut sql, step);
            }
        }
        // 3) 起始步骤。
        let start_step = if self.steps.is_empty() {
            0
        } else {
            self.start_step_id
        };
        sql.push_str(&format!(
            "EXEC @ReturnCode = msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = {start_step} \n"
        ));
        push_exit_check(&mut sql);
        // 4) 删除已移除的旧步骤（降序）。
        let mut removed: Vec<i64> = original
            .step_ids
            .iter()
            .copied()
            .filter(|id| !self.steps.iter().any(|step| step.step_id == *id))
            .collect();
        removed.sort_unstable_by(|left, right| right.cmp(left));
        for step_id in removed {
            sql.push_str(&format!(
                "EXEC @ReturnCode = msdb.dbo.sp_delete_jobstep @job_id = @jobId, @step_id = {step_id} \n"
            ));
            push_exit_check(&mut sql);
        }

        // 计划：解除旧关联后重建。
        for name in &original.schedule_names {
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            sql.push_str(&format!(
                "EXEC @ReturnCode = msdb.dbo.sp_detach_schedule @job_id = @jobId, @schedule_name = {}, @delete_unused_schedule = 1 \n",
                sql_n_string_literal(name)
            ));
            push_exit_check(&mut sql);
        }
        for schedule in &self.schedules {
            push_schedule_add(&mut sql, schedule);
        }

        // 目标：列表变化时删除旧目标再添加新目标。
        let new_targets = self.normalized_targets();
        if !targets_equal(&original.targets, &new_targets) {
            for old in normalized_target_list(&original.targets) {
                sql.push_str(&format!(
                    "EXEC @ReturnCode = msdb.dbo.sp_delete_jobserver @job_id = @jobId, @server_name = {} \n",
                    sql_n_string_literal(&old)
                ));
                push_exit_check(&mut sql);
            }
            for new in new_targets {
                sql.push_str(&format!(
                    "EXEC @ReturnCode = msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = {} \n",
                    sql_n_string_literal(&new)
                ));
                push_exit_check(&mut sql);
            }
        }

        push_script_end(&mut sql);
        Ok(sql)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AgentJobDialogState {
    pub draft: AgentJobDraft,
    pub selected_step: Option<usize>,
    pub selected_schedule: Option<usize>,
    pub step_page: AgentJobStepPage,
    pub target_input: String,
    pub message: Option<String>,
    pub error: Option<String>,
    pub sql_preview_open: bool,
}

impl AgentJobDialogState {
    pub(crate) fn new(draft: AgentJobDraft) -> Self {
        let selected_step = (!draft.steps.is_empty()).then_some(0);
        let selected_schedule = (!draft.schedules.is_empty()).then_some(0);
        Self {
            draft,
            selected_step,
            selected_schedule,
            step_page: AgentJobStepPage::General,
            target_input: String::new(),
            message: None,
            error: None,
            sql_preview_open: true,
        }
    }

    pub(crate) fn add_step(&mut self) -> usize {
        let index = self.draft.add_step();
        self.selected_step = Some(index);
        self.step_page = AgentJobStepPage::General;
        index
    }

    pub(crate) fn delete_selected_step(&mut self) {
        let Some(index) = self.selected_step else {
            return;
        };
        self.selected_step = self.draft.remove_step(index);
        self.step_page = AgentJobStepPage::General;
    }

    pub(crate) fn move_selected_step_up(&mut self) {
        let Some(index) = self.selected_step else {
            return;
        };
        if let Some(new_index) = self.draft.move_step_up(index) {
            self.selected_step = Some(new_index);
        }
    }

    pub(crate) fn move_selected_step_down(&mut self) {
        let Some(index) = self.selected_step else {
            return;
        };
        if let Some(new_index) = self.draft.move_step_down(index) {
            self.selected_step = Some(new_index);
        }
    }

    pub(crate) fn add_schedule(&mut self) -> usize {
        let index = self.draft.add_schedule();
        self.selected_schedule = Some(index);
        index
    }

    pub(crate) fn delete_selected_schedule(&mut self) {
        let Some(index) = self.selected_schedule else {
            return;
        };
        self.selected_schedule = self.draft.remove_schedule(index);
    }

    pub(crate) fn preview_sql(&self) -> Result<String, AgentJobValidationError> {
        if self.draft.is_edit() {
            self.draft.update_sql()
        } else {
            self.draft.create_sql()
        }
    }
}

pub(crate) const AGENT_LOG_LIMIT: usize = 200;
pub(crate) const AGENT_LOG_JOB_LIST_MIN_HEIGHT: f32 = 60.0;
pub(crate) const AGENT_LOG_JOB_LIST_MAX_HEIGHT: f32 = 520.0;
pub(crate) const AGENT_LOG_JOB_LIST_DEFAULT_HEIGHT: f32 = 240.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AgentJobLogEntry {
    pub job_name: String,
    pub run_date: String,
    pub run_time: String,
    pub run_duration: i64,
    pub step_id: i64,
    pub step_name: String,
    pub run_status: i64,
    pub message: String,
}

impl AgentJobLogEntry {
    pub(crate) fn status_label(&self) -> &'static str {
        match self.run_status {
            0 => "失败",
            1 => "成功",
            2 => "重试",
            3 => "已取消",
            4 => "执行中",
            _ => "未知",
        }
    }

    /// 格式化为 `YYYY-MM-DD HH:MM:SS`；原始值不合法时退回原字段。
    pub(crate) fn time_label(&self) -> String {
        let date = self.run_date.trim();
        let time = self.run_time.trim();
        if date.len() == 8
            && time.len() == 6
            && date.bytes().all(|byte| byte.is_ascii_digit())
            && time.bytes().all(|byte| byte.is_ascii_digit())
        {
            format!(
                "{}-{}-{} {}:{}:{}",
                &date[0..4],
                &date[4..6],
                &date[6..8],
                &time[0..2],
                &time[2..4],
                &time[4..6]
            )
        } else {
            format!("{date} {time}").trim().to_string()
        }
    }

    /// 将 `sysjobhistory.run_duration`（HHMMSS）格式化为 `HH:MM:SS`。
    pub(crate) fn duration_label(&self) -> String {
        format_run_duration(self.run_duration)
    }

    pub(crate) fn step_label(&self) -> String {
        let name = self.step_name.trim();
        if name.is_empty() {
            self.step_id.to_string()
        } else {
            format!("{} · {name}", self.step_id)
        }
    }
}

fn format_run_duration(value: i64) -> String {
    if value <= 0 {
        return "00:00:00".into();
    }
    let seconds = value % 100;
    let minutes = (value / 100) % 100;
    let hours = value / 10_000;
    format!("{hours:02}:{minutes:02}:{seconds:02}")
}

#[derive(Clone, Debug)]
pub(crate) struct AgentLogDialogState {
    pub connection_id: u64,
    /// 当前选中的作业筛选；`None` 表示查看全部作业日志。
    pub job: Option<String>,
    /// 筛选输入框里的文字，用于实时筛选可选作业。
    pub job_query: String,
    /// 供筛选输入框选择的作业名称列表。
    pub jobs: Vec<String>,
    /// 作业筛选下拉列表的高度（可通过拖动调整显示的作业数量）。
    pub job_list_height: f32,
    /// 是否正在拖动下拉列表高度。
    pub job_list_resizing: bool,
    pub entries: Vec<AgentJobLogEntry>,
    pub error: Option<String>,
}

impl AgentLogDialogState {
    pub(crate) fn new(connection_id: u64, job: Option<String>) -> Self {
        let job = normalize_job_filter(job);
        Self {
            connection_id,
            job_query: job.clone().unwrap_or_default(),
            job,
            jobs: Vec::new(),
            job_list_height: AGENT_LOG_JOB_LIST_DEFAULT_HEIGHT,
            job_list_resizing: false,
            entries: Vec::new(),
            error: None,
        }
    }

    pub(crate) fn set_job_filter(&mut self, job: Option<String>) {
        self.job = normalize_job_filter(job);
        self.job_query = self.job.clone().unwrap_or_default();
        self.ensure_selected_job_option();
    }

    /// 保证当前选中的作业始终出现在下拉选项里（例如作业列表读取失败时）。
    pub(crate) fn ensure_selected_job_option(&mut self) {
        let Some(job) = self.job.as_deref() else {
            return;
        };
        if !self.jobs.iter().any(|name| name == job) {
            self.jobs.push(job.to_string());
            self.jobs.sort_by_key(|name| name.to_lowercase());
        }
    }
}

fn normalize_job_filter(job: Option<String>) -> Option<String> {
    job.map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// 按输入内容（不区分大小写）筛选作业名称。
pub(crate) fn filter_job_names<'a>(jobs: &'a [String], query: &str) -> Vec<&'a str> {
    let query = query.trim().to_lowercase();
    jobs.iter()
        .filter(|job| query.is_empty() || job.to_lowercase().contains(&query))
        .map(String::as_str)
        .collect()
}

/// 回车时从作业列表里解析要应用的作业：优先精确匹配，其次包含匹配。
pub(crate) fn resolve_job_query(jobs: &[String], query: &str) -> Option<String> {
    let query = query.trim();
    if query.is_empty() {
        return None;
    }
    let lower = query.to_lowercase();
    jobs.iter()
        .find(|job| job.to_lowercase() == lower)
        .or_else(|| jobs.iter().find(|job| job.to_lowercase().contains(&lower)))
        .cloned()
}

pub(crate) fn mssql_agent_job_names_sql() -> &'static str {
    "SELECT j.name FROM msdb.dbo.sysjobs j ORDER BY j.name"
}

pub(crate) fn parse_agent_job_names(result: &QueryResult) -> Vec<String> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let name = cell_text(row, 0).trim().to_string();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

pub(crate) fn mssql_agent_job_logs_sql(job: Option<&str>) -> String {
    let filter = match job.map(str::trim).filter(|value| !value.is_empty()) {
        Some(job) => format!(" WHERE j.name = N'{}'", job.replace('\'', "''")),
        None => String::new(),
    };
    format!(
        "SELECT TOP ({AGENT_LOG_LIMIT}) j.name, \
                CONVERT(varchar(8), h.run_date), h.run_time, ISNULL(h.run_duration, 0), \
                h.step_id, ISNULL(h.step_name, N''), h.run_status, ISNULL(h.message, N'')\n\
         FROM msdb.dbo.sysjobhistory h\n\
         JOIN msdb.dbo.sysjobs j ON j.job_id = h.job_id{filter}\n\
         ORDER BY h.run_date DESC, h.run_time DESC, h.step_id DESC"
    )
}

pub(crate) fn parse_agent_job_logs(result: &QueryResult) -> Vec<AgentJobLogEntry> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let job_name = cell_text(row, 0).trim().to_string();
            if job_name.is_empty() {
                return None;
            }
            let run_date = cell_text(row, 1).trim().to_string();
            let run_time_raw = cell_int(row, 2).rem_euclid(100_000_000);
            let run_time = format!("{run_time_raw:06}");
            let run_duration = cell_int(row, 3);
            let step_id = cell_int(row, 4);
            let step_name = cell_text(row, 5).trim().to_string();
            let run_status = cell_int(row, 6);
            let message = cell_text(row, 7).trim().to_string();
            Some(AgentJobLogEntry {
                job_name,
                run_date,
                run_time,
                run_duration,
                step_id,
                step_name,
                run_status,
                message,
            })
        })
        .collect()
}

fn push_category_block(sql: &mut String, category: &str) {
    let category_literal = sql_n_string_literal(category);
    sql.push_str(&format!(
        "/****** Object:  JobCategory [{}] ******/\n",
        category
    ));
    sql.push_str(&format!(
        "IF NOT EXISTS (SELECT name FROM msdb.dbo.syscategories WHERE name={} AND category_class=1)\n",
        category_literal
    ));
    sql.push_str("BEGIN\n");
    sql.push_str(&format!(
        "EXEC @ReturnCode = msdb.dbo.sp_add_category @class=N'JOB', @type=N'LOCAL', @name={}\n",
        category_literal
    ));
    sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n\nEND\n\n");
}

fn push_exit_check(sql: &mut String) {
    sql.push_str("IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback\n");
}

fn push_step_add(sql: &mut String, step: &AgentJobStepDraft) {
    let mut params = vec!["@job_id=@jobId".to_string()];
    params.extend(step_params(step, Some(step.step_id)));
    sql.push_str(&format!(
        "/****** Object:  Step [{}] ******/\n",
        step.name.trim()
    ));
    sql.push_str(&format!(
        "EXEC @ReturnCode = msdb.dbo.sp_add_jobstep {} \n",
        params.join(", \n\t\t")
    ));
    push_exit_check(sql);
}

fn push_step_update(sql: &mut String, step: &AgentJobStepDraft) {
    let mut params = vec![
        "@job_id = @jobId".to_string(),
        format!("@step_id = {}", step.step_id),
    ];
    params.extend(step_params(step, None));
    sql.push_str(&format!(
        "/****** Object:  Step [{}] ******/\n",
        step.name.trim()
    ));
    sql.push_str(&format!(
        "EXEC @ReturnCode = msdb.dbo.sp_update_jobstep {} \n",
        params.join(", \n\t\t")
    ));
    push_exit_check(sql);
}

fn step_params(step: &AgentJobStepDraft, explicit_id: Option<i64>) -> Vec<String> {
    let success_step_id = if step.on_success_action == 4 {
        step.on_success_step_id
    } else {
        0
    };
    let fail_step_id = if step.on_fail_action == 4 {
        step.on_fail_step_id
    } else {
        0
    };
    let mut params = vec![format!(
        "@step_name={}",
        sql_n_string_literal(step.name.trim())
    )];
    if let Some(step_id) = explicit_id {
        params.push(format!("@step_id={step_id}"));
    }
    params.extend([
        format!("@cmdexec_success_code={}", step.cmdexec_success_code),
        format!("@on_success_action={}", step.on_success_action),
        format!("@on_success_step_id={success_step_id}"),
        format!("@on_fail_action={}", step.on_fail_action),
        format!("@on_fail_step_id={fail_step_id}"),
        format!("@retry_attempts={}", step.retry_attempts),
        format!("@retry_interval={}", step.retry_interval),
        format!("@os_run_priority={}", step.os_run_priority),
        format!("@subsystem={}", sql_n_string_literal(step.subsystem.trim())),
        format!("@command={}", sql_n_string_literal(&step.command)),
    ]);
    if !step.database_name.trim().is_empty() {
        params.push(format!(
            "@database_name={}",
            sql_n_string_literal(step.database_name.trim())
        ));
    }
    if !step.database_user_name.trim().is_empty() {
        params.push(format!(
            "@database_user_name={}",
            sql_n_string_literal(step.database_user_name.trim())
        ));
    }
    if !step.additional_parameters.trim().is_empty() {
        params.push(format!(
            "@additional_parameters={}",
            sql_n_string_literal(step.additional_parameters.trim())
        ));
    }
    if !step.output_file_name.trim().is_empty() {
        params.push(format!(
            "@output_file_name={}",
            sql_n_string_literal(step.output_file_name.trim())
        ));
    }
    if !step.proxy_name.trim().is_empty() {
        params.push(format!(
            "@proxy_name={}",
            sql_n_string_literal(step.proxy_name.trim())
        ));
    }
    params.push(format!("@flags={}", step.flags));
    params
}

fn push_schedule_add(sql: &mut String, schedule: &AgentJobScheduleDraft) {
    let start_date = parse_schedule_date(&schedule.active_start_date).unwrap_or(0);
    let end_date = parse_schedule_date(&schedule.active_end_date).unwrap_or(0);
    let start_time = parse_schedule_time(&schedule.active_start_time).unwrap_or(0);
    let end_time = parse_schedule_time(&schedule.active_end_time).unwrap_or(0);
    let params = [
        "@job_id=@jobId".to_string(),
        format!("@name={}", sql_n_string_literal(schedule.name.trim())),
        format!("@enabled={}", i64::from(schedule.enabled)),
        format!("@freq_type={}", schedule.freq_type),
        format!("@freq_interval={}", schedule.freq_interval),
        format!("@freq_subday_type={}", schedule.freq_subday_type),
        format!("@freq_subday_interval={}", schedule.freq_subday_interval),
        format!(
            "@freq_relative_interval={}",
            schedule.freq_relative_interval
        ),
        format!(
            "@freq_recurrence_factor={}",
            schedule.freq_recurrence_factor
        ),
        format!("@active_start_date={start_date}"),
        format!("@active_end_date={end_date}"),
        format!("@active_start_time={start_time}"),
        format!("@active_end_time={end_time}"),
    ];
    sql.push_str(&format!(
        "/****** Object:  Schedule [{}] ******/\n",
        schedule.name.trim()
    ));
    sql.push_str(&format!(
        "EXEC @ReturnCode = msdb.dbo.sp_add_jobschedule {} \n",
        params.join(", \n\t\t")
    ));
    push_exit_check(sql);
}

fn push_script_end(sql: &mut String) {
    sql.push_str(
        "COMMIT TRANSACTION\nGOTO EndSave\nQuitWithRollback:\n    IF (@@TRANCOUNT > 0) ROLLBACK TRANSACTION\nEndSave:\nGO\n",
    );
}

fn parse_schedule_date(value: &str) -> Result<i64, ()> {
    let value = value.trim();
    if value.len() != 8 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(());
    }
    let number = value.parse::<i64>().map_err(|_| ())?;
    let year = number / 10_000;
    let month = (number / 100) % 100;
    let day = number % 100;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
        return Err(());
    }
    let days = days_in_month(year, month);
    if !(1..=days).contains(&day) {
        return Err(());
    }
    Ok(number)
}

fn parse_schedule_time(value: &str) -> Result<i64, ()> {
    let value = value.trim();
    if value.len() != 6 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(());
    }
    let number = value.parse::<i64>().map_err(|_| ())?;
    let hour = number / 10_000;
    let minute = (number / 100) % 100;
    let second = number % 100;
    if hour > 23 || minute > 59 || second > 59 {
        return Err(());
    }
    Ok(number)
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn display_date(value: &str) -> String {
    let value = value.trim();
    if value.len() == 8 {
        format!("{}-{}-{}", &value[0..4], &value[4..6], &value[6..8])
    } else {
        value.to_string()
    }
}

fn display_time(value: &str) -> String {
    let value = value.trim();
    if value.len() == 6 {
        format!("{}:{}:{}", &value[0..2], &value[2..4], &value[4..6])
    } else {
        value.to_string()
    }
}

fn today_yyyymmdd() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| (duration.as_secs() / 86_400) as i64)
        .unwrap_or(0);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}{month:02}{day:02}")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, i64, i64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

pub(crate) fn sql_n_string_literal(value: &str) -> String {
    format!("N'{}'", value.replace('\'', "''"))
}

fn normalize_target(target: &str) -> String {
    let trimmed = target.trim();
    if trimmed.eq_ignore_ascii_case("(local)") {
        "(local)".to_string()
    } else {
        trimmed.to_string()
    }
}

fn normalized_target_list(targets: &[String]) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    for target in targets {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            continue;
        }
        let normalized = normalize_target(trimmed);
        if !result
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&normalized))
        {
            result.push(normalized);
        }
    }
    result
}

fn targets_equal(left: &[String], right: &[String]) -> bool {
    let left = normalized_target_list(left);
    let right = normalized_target_list(right);
    left.len() == right.len()
        && left
            .iter()
            .all(|item| right.iter().any(|other| other.eq_ignore_ascii_case(item)))
}

/// 执行脚本前移除独立成行的 `GO` 批分隔符（TDS 批内不能发送 `GO`）。
pub(crate) fn execution_sql(script: &str) -> String {
    let mut result = String::new();
    for line in script.lines() {
        if line.trim().eq_ignore_ascii_case("GO") {
            continue;
        }
        result.push_str(line);
        result.push('\n');
    }
    result
}

pub(crate) fn mssql_agent_job_alerts_sql(job: &str) -> String {
    format!(
        "SELECT a.name, ISNULL(a.severity, 0), ISNULL(a.message_id, 0) \
         FROM msdb.dbo.sysalerts a \
         JOIN msdb.dbo.sysjobs j ON j.job_id = a.job_id \
         WHERE j.name = N'{}' \
         ORDER BY a.name",
        job.replace('\'', "''")
    )
}

fn cell_text(row: &[DbValue], index: usize) -> String {
    match row.get(index) {
        Some(DbValue::Null) | None => String::new(),
        Some(value) => value.display(),
    }
}

fn cell_int(row: &[DbValue], index: usize) -> i64 {
    match row.get(index) {
        Some(DbValue::Integer(value)) => *value,
        Some(DbValue::Real(value)) => *value as i64,
        Some(DbValue::Text(value)) => value.trim().parse().unwrap_or(0),
        _ => 0,
    }
}

pub(crate) fn parse_agent_job_alerts(result: &QueryResult) -> Vec<AgentJobAlert> {
    result
        .rows
        .iter()
        .filter_map(|row| {
            let name = cell_text(row, 0).trim().to_string();
            if name.is_empty() {
                return None;
            }
            Some(AgentJobAlert {
                name,
                severity: cell_int(row, 1),
                message_id: cell_int(row, 2),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
