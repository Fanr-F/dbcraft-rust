use super::*;
use std::time::Duration;

fn populated_draft() -> AgentJobDraft {
    let mut draft = AgentJobDraft::new(7);
    draft.name = "nightly's job".into();
    draft.description = "desc 'x'".into();
    draft.category = "[Uncategorized (Local)]".into();
    draft.owner_login = "sa".into();
    draft.notify_level_email = 1;
    draft.notify_email_operator = "ops".into();
    let first = draft.add_step();
    draft.steps[first].name = "步骤 1".into();
    draft.steps[first].command = "SELECT 1;".into();
    draft.steps[first].on_success_action = 4;
    draft.steps[first].on_success_step_id = 2;
    draft.steps[first].retry_attempts = 2;
    draft.steps[first].retry_interval = 5;
    let second = draft.add_step();
    draft.steps[second].name = "步骤 2".into();
    draft.steps[second].subsystem = "CmdExec".into();
    draft.steps[second].command = "echo 'done'".into();
    draft.steps[second].database_name.clear();
    draft.steps[second].proxy_name = "proxy_a".into();
    draft.steps[second].output_file_name = "C:\\temp\\out.txt".into();
    let schedule = draft.add_schedule();
    draft.schedules[schedule].name = "每日计划".into();
    draft.schedules[schedule].active_start_date = "20261221".into();
    draft.schedules[schedule].active_start_time = "020000".into();
    draft.multi_server = true;
    draft.targets = vec!["(local)".into(), "MSX\\srv2".into()];
    draft
}

#[test]
fn new_agent_job_draft_defaults_match_ssms() {
    let draft = AgentJobDraft::new(12);
    assert_eq!(draft.connection_id, 12);
    assert_eq!(draft.page, AgentJobPage::General);
    assert!(draft.original.is_none());
    assert!(draft.name.is_empty());
    assert!(draft.enabled);
    assert_eq!(draft.category, "[Uncategorized (Local)]");
    assert_eq!(draft.notify_level_eventlog, 2);
    assert_eq!(draft.notify_level_email, 0);
    assert_eq!(draft.notify_level_netsend, 0);
    assert_eq!(draft.notify_level_page, 0);
    assert_eq!(draft.delete_level, 0);
    assert!(!draft.multi_server);
    assert_eq!(draft.targets, vec!["(local)".to_string()]);
    assert!(draft.steps.is_empty());
    assert!(draft.schedules.is_empty());
    assert!(draft.alerts.is_empty());

    let state = AgentJobDialogState::new(draft);
    assert_eq!(state.selected_step, None);
    assert_eq!(state.selected_schedule, None);
    assert_eq!(state.step_page, AgentJobStepPage::General);
    assert!(state.sql_preview_open);
}

#[test]
fn agent_job_validation_requires_name_and_valid_steps() {
    let mut draft = AgentJobDraft::new(1);
    let error = draft.validate().unwrap_err();
    assert_eq!(error.page, AgentJobPage::General);
    assert_eq!(error.message, "作业名称不能为空。");

    draft.name = "nightly".into();
    draft.validate().unwrap();

    let index = draft.add_step();
    assert_eq!(draft.steps[index].step_id, 1);
    assert_eq!(draft.steps[index].name, "步骤 1");
    assert_eq!(draft.steps[index].subsystem, "TSQL");
    assert_eq!(draft.steps[index].database_name, "master");
    assert_eq!(draft.start_step_id, 1);

    let error = draft.validate().unwrap_err();
    assert_eq!(error.page, AgentJobPage::Steps);
    assert!(error.message.contains("缺少命令"));

    draft.steps[index].command = "SELECT 1;".into();
    draft.validate().unwrap();

    draft.add_step();
    draft.steps[1].command = "SELECT 2;".into();
    draft.steps[1].name = "步骤 1".into();
    let error = draft.validate().unwrap_err();
    assert!(error.message.contains("步骤名称「步骤 1」重复"));

    draft.steps[1].name = "步骤 2".into();
    draft.validate().unwrap();

    draft.steps[0].on_success_action = 4;
    draft.steps[0].on_success_step_id = 1;
    let error = draft.validate().unwrap_err();
    assert!(error.message.contains("不能指向自身"));
    draft.steps[0].on_success_step_id = 2;
    draft.validate().unwrap();
    draft.steps[0].on_success_step_id = 99;
    let error = draft.validate().unwrap_err();
    assert!(error.message.contains("成功跳转目标无效"));
    draft.steps[0].on_success_step_id = 2;

    draft.start_step_id = 99;
    let error = draft.validate().unwrap_err();
    assert_eq!(error.message, "起始步骤无效。");
    draft.start_step_id = 1;

    draft.steps[0].retry_attempts = -1;
    assert!(draft.validate().unwrap_err().message.contains("重试次数"));
    draft.steps[0].retry_attempts = 0;
    draft.steps[0].retry_interval = -1;
    assert!(draft.validate().unwrap_err().message.contains("重试间隔"));
    draft.steps[0].retry_interval = 0;

    draft.steps[0].os_run_priority = 21;
    assert!(draft.validate().unwrap_err().message.contains("运行优先级"));
    draft.steps[0].os_run_priority = -20;
    draft.validate().unwrap();

    // 删除正在作为起始步骤的步骤后，起始步骤回退到剩余首个。
    assert_eq!(draft.remove_step(0), Some(0));
    assert_eq!(draft.steps.len(), 1);
    assert_eq!(draft.start_step_id, 2);
    assert_eq!(draft.remove_step(0), None);
    assert_eq!(draft.start_step_id, 0);
}

#[test]
fn agent_job_validation_checks_schedule_fields() {
    let mut draft = AgentJobDraft::new(1);
    draft.name = "nightly".into();
    let index = draft.add_schedule();
    assert_eq!(draft.schedules[index].name, "计划 1");
    assert_eq!(draft.schedules[index].freq_type, 4);
    draft.validate().unwrap();

    draft.schedules[index].name = " ".into();
    let error = draft.validate().unwrap_err();
    assert_eq!(error.page, AgentJobPage::Schedules);
    assert_eq!(error.message, "计划名称不能为空。");
    draft.schedules[index].name = "每日计划".into();

    let second = draft.add_schedule();
    assert_eq!(draft.schedules[second].name, "计划 1");
    draft.schedules[second].name = "每日计划".into();
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("计划名称「每日计划」重复")
    );
    draft.schedules[second].name = "第二计划".into();

    draft.schedules[index].active_start_date = "20261301".into();
    assert!(draft.validate().unwrap_err().message.contains("开始日期"));
    draft.schedules[index].active_start_date = "20261221".into();
    draft.schedules[index].active_end_date = "20261220".into();
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("结束时间不能早于开始时间")
    );
    draft.schedules[index].active_end_date = "20261221".into();
    draft.schedules[index].active_end_time = "010000".into();
    draft.schedules[index].active_start_time = "020000".into();
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("结束时间不能早于开始时间")
    );
    draft.schedules[index].active_end_date = "99991231".into();
    draft.schedules[index].active_end_time = "235959".into();

    draft.schedules[index].active_start_time = "250000".into();
    assert!(draft.validate().unwrap_err().message.contains("开始时间"));
    draft.schedules[index].active_start_time = "020000".into();

    draft.schedules[index].freq_type = 99;
    assert!(draft.validate().unwrap_err().message.contains("类型无效"));
    draft.schedules[index].set_freq_type(8);
    assert_eq!(draft.schedules[index].freq_interval, 1);
    assert_eq!(draft.schedules[index].freq_recurrence_factor, 1);
    draft.schedules[index].freq_interval = 0;
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("至少选择一天")
    );
    draft.schedules[index].freq_interval = 1 | 8;
    draft.validate().unwrap();

    draft.schedules[index].set_freq_type(16);
    draft.schedules[index].freq_interval = 32;
    assert!(draft.validate().unwrap_err().message.contains("1 到 31"));
    draft.schedules[index].freq_interval = 15;
    draft.schedules[index].freq_subday_type = 4;
    draft.schedules[index].freq_subday_interval = 0;
    assert!(draft.validate().unwrap_err().message.contains("每日频率"));
    draft.schedules[index].freq_subday_interval = 5;
    draft.validate().unwrap();
    draft.schedules[index].active_start_time = "050000".into();
    draft.schedules[index].active_end_time = "040000".into();
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("结束时间必须晚于开始时间")
    );
    draft.schedules[index].active_start_time = "020000".into();
    draft.schedules[index].active_end_time = "235959".into();

    draft.schedules[index].set_freq_type(32);
    assert_eq!(draft.schedules[index].freq_interval, 8);
    assert_eq!(draft.schedules[index].freq_relative_interval, 1);
    draft.schedules[index].freq_relative_interval = 3;
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("相对间隔无效")
    );
    draft.schedules[index].freq_relative_interval = 16;
    draft.schedules[index].freq_interval = 10;
    draft.validate().unwrap();

    for freq_type in [1, 64, 128] {
        draft.schedules[index].set_freq_type(freq_type);
        draft.validate().unwrap();
    }

    draft.schedules[index].set_freq_type(1);
    draft.validate().unwrap();
    draft.schedules[index].set_one_time(false);
    assert_eq!(draft.schedules[index].freq_type, 4);
    assert!(!draft.schedules[index].is_one_time());
    draft.schedules[index].set_one_time(true);
    assert_eq!(draft.schedules[index].freq_type, 1);
    assert!(draft.schedules[index].is_one_time());
    draft.validate().unwrap();
}

#[test]
fn agent_job_validation_checks_notifications_and_targets() {
    let mut draft = AgentJobDraft::new(1);
    draft.name = "nightly".into();

    draft.notify_level_eventlog = 4;
    let error = draft.validate().unwrap_err();
    assert_eq!(error.page, AgentJobPage::Notifications);
    assert!(error.message.contains("事件日志"));
    draft.notify_level_eventlog = 2;

    draft.notify_level_email = 1;
    let error = draft.validate().unwrap_err();
    assert!(error.message.contains("电子邮件通知"));
    draft.notify_email_operator = "ops".into();
    draft.validate().unwrap();

    draft.notify_level_netsend = 3;
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("网络发送通知")
    );
    draft.notify_netsend_operator = "ops".into();
    draft.notify_level_page = 1;
    assert!(draft.validate().unwrap_err().message.contains("寻呼通知"));
    draft.notify_page_operator = "ops".into();
    draft.delete_level = -1;
    assert!(draft.validate().unwrap_err().message.contains("自动删除"));
    draft.delete_level = 0;
    draft.validate().unwrap();

    draft.multi_server = true;
    draft.targets = vec!["  ".into()];
    let error = draft.validate().unwrap_err();
    assert_eq!(error.page, AgentJobPage::Targets);
    assert!(error.message.contains("名称不能为空"));
    draft.targets = vec!["srv1".into(), "SRV1".into()];
    assert!(
        draft
            .validate()
            .unwrap_err()
            .message
            .contains("「SRV1」重复")
    );
    draft.targets = vec!["srv1".into(), "(LOCAL)".into(), "srv2".into()];
    draft.validate().unwrap();
    draft.multi_server = false;
    draft.targets.clear();
    draft.validate().unwrap();
}

#[test]
fn agent_job_create_sql_matches_ssms_script_style() {
    let draft = populated_draft();
    let sql = draft.create_sql().unwrap();
    for expected in [
        "USE [msdb]\nGO\n",
        "BEGIN TRANSACTION",
        "SELECT @ReturnCode = 0",
        "IF NOT EXISTS (SELECT name FROM msdb.dbo.syscategories",
        "msdb.dbo.sp_add_category @class=N'JOB', @type=N'LOCAL'",
        "DECLARE @jobId BINARY(16)",
        "msdb.dbo.sp_add_job",
        "@job_name=N'nightly''s job'",
        "@description=N'desc ''x'''",
        "@category_name=N'[Uncategorized (Local)]'",
        "@owner_login_name=N'sa'",
        "@notify_level_eventlog=2",
        "@notify_level_email=1",
        "@notify_email_operator_name=N'ops'",
        "@job_id = @jobId OUTPUT",
        "msdb.dbo.sp_add_jobstep",
        "@step_id=1",
        "@step_name=N'步骤 1'",
        "@command=N'SELECT 1;'",
        "@on_success_action=4",
        "@on_success_step_id=2",
        "@retry_attempts=2",
        "@retry_interval=5",
        "@step_id=2",
        "@subsystem=N'CmdExec'",
        "@command=N'echo ''done'''",
        "@proxy_name=N'proxy_a'",
        "@output_file_name=N'C:\\temp\\out.txt'",
        "msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = 1",
        "msdb.dbo.sp_add_jobschedule",
        "@name=N'每日计划'",
        "@freq_type=4",
        "@freq_interval=1",
        "@freq_subday_type=1",
        "@active_start_date=20261221",
        "@active_end_date=99991231",
        "@active_start_time=20000",
        "@active_end_time=235959",
        "msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'",
        "msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'MSX\\srv2'",
        "IF (@@ERROR <> 0 OR @ReturnCode <> 0) GOTO QuitWithRollback",
        "COMMIT TRANSACTION",
        "QuitWithRollback:",
        "IF (@@TRANCOUNT > 0) ROLLBACK TRANSACTION",
        "EndSave:\nGO\n",
    ] {
        assert!(
            sql.contains(expected),
            "generated SQL missing {expected}:\n{sql}"
        );
    }
    // 第二个步骤清空了数据库名，脚本中只应出现第一个步骤的 @database_name。
    assert_eq!(sql.matches("@database_name=").count(), 1);
}

#[test]
fn agent_job_create_sql_handles_optional_fields_and_no_steps() {
    let mut draft = AgentJobDraft::new(1);
    draft.name = "plain".into();
    draft.category = "  ".into();
    draft.description = String::new();
    let sql = draft.create_sql().unwrap();
    assert!(sql.contains("@category_name=N'[Uncategorized (Local)]'"));
    assert!(sql.contains(
        "sp_add_category @class=N'JOB', @type=N'LOCAL', @name=N'[Uncategorized (Local)]'"
    ));
    assert!(!sql.contains("@owner_login_name"));
    assert!(!sql.contains("@notify_email_operator_name"));
    assert!(!sql.contains("@notify_netsend_operator_name"));
    assert!(!sql.contains("@notify_page_operator_name"));
    assert!(!sql.contains("sp_add_jobstep"));
    assert!(!sql.contains("@start_step_id"));
    assert!(sql.contains("sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'"));

    let mut draft = populated_draft();
    draft.steps[0].database_user_name = "app_user".into();
    draft.steps[0].additional_parameters = "-p extra".into();
    draft.notify_level_netsend = 1;
    draft.notify_netsend_operator = "netops".into();
    draft.notify_level_page = 1;
    draft.notify_page_operator = "pageops".into();
    let sql = draft.create_sql().unwrap();
    assert!(sql.contains("@database_name=N'master'"));
    assert!(sql.contains("@database_user_name=N'app_user'"));
    assert!(sql.contains("@additional_parameters=N'-p extra'"));
    assert!(sql.contains("@notify_netsend_operator_name=N'netops'"));
    assert!(sql.contains("@notify_page_operator_name=N'pageops'"));

    // 通知级别为 0 时即使残留操作员文本也不写入脚本。
    draft.notify_level_netsend = 0;
    draft.notify_netsend_operator = "netops".into();
    let sql = draft.create_sql().unwrap();
    assert!(!sql.contains("@notify_netsend_operator_name"));
}

#[test]
fn agent_job_update_sql_rewrites_steps_schedules_and_targets() {
    let mut draft = populated_draft();
    draft.original = Some(AgentJobOriginal {
        name: "old name".into(),
        step_ids: vec![1, 2, 4],
        schedule_names: vec!["old 'schedule'".into()],
        targets: vec!["(LOCAL)".into(), "srv_old".into()],
    });
    draft.name = "new name".into();
    // 保留步骤 1 并改名；步骤 2 被移除；新增步骤 5；原步骤 4 不在草稿里（应删除）。
    draft.steps[0].name = "步骤 1 改".into();
    draft.steps[0].on_success_action = 1;
    draft.steps[0].on_success_step_id = 0;
    draft.steps[1].step_id = 5;
    draft.steps[1].name = "新增步骤".into();
    draft.start_step_id = 5;
    draft.schedules[0].name = "新计划".into();
    draft.multi_server = true;
    draft.targets = vec!["(local)".into(), "srv_new".into()];

    let sql = draft.update_sql().unwrap();
    for expected in [
        "BEGIN TRANSACTION",
        "DECLARE @jobId BINARY(16)",
        "SELECT @jobId = job_id FROM msdb.dbo.sysjobs WHERE name = N'old name'",
        "IF @jobId IS NULL",
        "RAISERROR(N'未找到作业「old name」', 16, 1)",
        "msdb.dbo.sp_add_category @class=N'JOB', @type=N'LOCAL'",
        "msdb.dbo.sp_update_job @job_id = @jobId",
        "@new_name=N'new name'",
        "@description=N'desc ''x'''",
        "@notify_email_operator_name=N'ops'",
        "msdb.dbo.sp_add_jobstep @job_id=@jobId",
        "@step_id=5",
        "@step_name=N'新增步骤'",
        "msdb.dbo.sp_update_jobstep @job_id = @jobId",
        "@step_id = 1",
        "@step_name=N'步骤 1 改'",
        "@on_success_action=1",
        "msdb.dbo.sp_update_job @job_id = @jobId, @start_step_id = 5",
        "msdb.dbo.sp_delete_jobstep @job_id = @jobId, @step_id = 4",
        "msdb.dbo.sp_delete_jobstep @job_id = @jobId, @step_id = 2",
        "msdb.dbo.sp_detach_schedule @job_id = @jobId, @schedule_name = N'old ''schedule''', @delete_unused_schedule = 1",
        "msdb.dbo.sp_add_jobschedule",
        "@name=N'新计划'",
        "msdb.dbo.sp_delete_jobserver @job_id = @jobId, @server_name = N'(local)'",
        "msdb.dbo.sp_delete_jobserver @job_id = @jobId, @server_name = N'srv_old'",
        "msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'(local)'",
        "msdb.dbo.sp_add_jobserver @job_id = @jobId, @server_name = N'srv_new'",
        "COMMIT TRANSACTION",
        "ROLLBACK TRANSACTION",
        "EndSave:\nGO\n",
    ] {
        assert!(
            sql.contains(expected),
            "update SQL missing {expected}:\n{sql}"
        );
    }
    // 删除步骤必须降序：4 在 2 之前。
    let delete_4 = sql.find("@step_id = 4").unwrap();
    let delete_2 = sql.find("@step_id = 2").unwrap();
    assert!(delete_4 < delete_2);
    assert!(!sql.contains("sp_add_job @job_name"));
    assert_eq!(sql.matches("sp_add_jobstep").count(), 1);
    assert_eq!(sql.matches("sp_update_jobstep").count(), 1);
    assert_eq!(sql.matches("sp_delete_jobstep").count(), 2);
}

#[test]
fn agent_job_update_sql_keeps_stable_ids_and_skips_unchanged_targets() {
    let mut draft = AgentJobDraft::new(1);
    draft.name = "nightly".into();
    draft.description = "same".into();
    draft.original = Some(AgentJobOriginal {
        name: "nightly".into(),
        step_ids: vec![1, 3],
        schedule_names: vec![],
        targets: vec!["(LOCAL)".into()],
    });
    draft.steps.push(AgentJobStepDraft {
        step_id: 1,
        name: "旧步骤".into(),
        command: "SELECT 1;".into(),
        ..AgentJobStepDraft::new(1, String::new())
    });
    draft.steps.push(AgentJobStepDraft {
        step_id: 3,
        name: "保留 ID 3".into(),
        command: "SELECT 3;".into(),
        ..AgentJobStepDraft::new(3, String::new())
    });
    draft.start_step_id = 3;

    let new_index = draft.add_step();
    assert_eq!(draft.steps[new_index].step_id, 4);
    draft.steps[new_index].name = "新步骤".into();
    draft.steps[new_index].command = "SELECT 4;".into();

    let sql = draft.update_sql().unwrap();
    assert!(!sql.contains("@new_name"));
    assert_eq!(sql.matches("sp_add_jobstep").count(), 1);
    assert_eq!(sql.matches("sp_update_jobstep").count(), 2);
    assert!(sql.contains("@step_id=4"));
    assert!(sql.contains("@step_id = 3"));
    assert!(!sql.contains("sp_delete_jobstep"));
    assert!(!sql.contains("sp_detach_schedule"));
    assert!(!sql.contains("sp_delete_jobserver"));
    assert!(!sql.contains("sp_add_jobserver"));
    assert!(sql.contains("@start_step_id = 3"));
}

#[test]
fn agent_job_move_step_reorders_ids_and_remaps_references() {
    let mut draft = AgentJobDraft::new(1);
    draft.name = "nightly".into();
    let first = draft.add_step();
    draft.steps[first].name = "A".into();
    draft.steps[first].command = "SELECT 1;".into();
    draft.steps[first].on_success_action = 4;
    draft.steps[first].on_success_step_id = 2;
    let second = draft.add_step();
    draft.steps[second].name = "B".into();
    draft.steps[second].command = "SELECT 2;".into();
    draft.steps[second].on_fail_action = 4;
    draft.steps[second].on_fail_step_id = 1;
    draft.start_step_id = 2;

    assert_eq!(draft.move_step_up(0), None);
    assert_eq!(draft.move_step_down(1), None);
    assert_eq!(draft.move_step_up(1), Some(0));
    assert_eq!(draft.steps[0].name, "B");
    assert_eq!(draft.steps[1].name, "A");
    assert_eq!(draft.steps[0].step_id, 1);
    assert_eq!(draft.steps[1].step_id, 2);
    // 起始步骤跟随 B 从旧 ID 2 映射为新 ID 1。
    assert_eq!(draft.start_step_id, 1);
    assert_eq!(draft.steps[0].on_fail_step_id, 2);
    assert_eq!(draft.steps[1].on_success_step_id, 1);
    draft.validate().unwrap();
    let sql = draft.create_sql().unwrap();
    let b_pos = sql.find("Step [B]").unwrap();
    let a_pos = sql.find("Step [A]").unwrap();
    assert!(b_pos < a_pos);
    assert!(sql.contains("@on_success_step_id=1"));
    assert!(sql.contains("@on_fail_step_id=2"));
    assert!(sql.contains("@start_step_id = 1"));

    assert_eq!(draft.move_step_down(0), Some(1));
    assert_eq!(draft.steps[0].name, "A");
    assert_eq!(draft.steps[1].name, "B");
    assert_eq!(draft.start_step_id, 2);
    assert_eq!(draft.steps[0].on_success_step_id, 2);
    assert_eq!(draft.steps[1].on_fail_step_id, 1);

    // 编辑模式重排已有步骤：按重新编号后的 step_id 更新内容，起始步骤同步。
    draft.original = Some(AgentJobOriginal {
        name: "nightly".into(),
        step_ids: vec![1, 2],
        schedule_names: vec![],
        targets: vec!["(local)".into()],
    });
    let update = draft.update_sql().unwrap();
    assert_eq!(update.matches("msdb.dbo.sp_update_jobstep").count(), 2);
    assert!(!update.contains("sp_add_jobstep"));
    assert!(!update.contains("sp_delete_jobstep"));
    assert!(update.contains("@step_id = 1"));
    assert!(update.contains("@step_name=N'A'"));
    assert!(update.contains("@step_id = 2"));
    assert!(update.contains("@step_name=N'B'"));
    assert!(update.contains("@start_step_id = 2"));
}

#[test]
fn agent_job_update_sql_rejects_missing_original() {
    let mut draft = AgentJobDraft::new(1);
    draft.name = "nightly".into();
    let error = draft.update_sql().unwrap_err();
    assert_eq!(error.page, AgentJobPage::General);
    assert!(error.message.contains("缺少原作业信息"));
}

#[test]
fn agent_job_schedule_summary_describes_frequencies() {
    let mut schedule = AgentJobScheduleDraft::new("plan".into());
    schedule.active_start_date = "20261221".into();
    schedule.active_start_time = "020000".into();
    let text = schedule.summary();
    assert!(text.contains("每天 02:00:00"), "{text}");
    assert!(text.contains("2026-12-21 ~ 9999-12-31"), "{text}");

    schedule.set_freq_type(8);
    schedule.freq_interval = 2 | 8;
    schedule.freq_recurrence_factor = 2;
    schedule.active_start_time = "013000".into();
    let text = schedule.summary();
    assert!(text.contains("每 2 周 周一、周三 01:30:00"), "{text}");

    schedule.set_freq_type(16);
    schedule.freq_interval = 15;
    schedule.freq_recurrence_factor = 3;
    assert!(schedule.summary().contains("每 3 月 15 日 01:30:00"));

    schedule.set_freq_type(32);
    schedule.freq_interval = 1;
    schedule.freq_relative_interval = 16;
    schedule.freq_recurrence_factor = 1;
    schedule.freq_subday_type = 1;
    schedule.active_start_time = "030000".into();
    assert!(schedule.summary().contains("每月最后一个周日 03:00:00"));

    schedule.set_freq_type(1);
    assert!(schedule.summary().contains("一次性 2026-12-21 03:00:00"));
    schedule.set_freq_type(64);
    assert!(schedule.summary().contains("SQL Server Agent 启动时"));
    schedule.set_freq_type(128);
    assert!(schedule.summary().contains("CPU 空闲时"));

    schedule.set_freq_type(4);
    schedule.freq_interval = 3;
    schedule.freq_subday_type = 4;
    schedule.freq_subday_interval = 10;
    assert!(schedule.summary().contains("每 3 天，每 10 分钟"));
}

#[test]
fn agent_job_execution_sql_strips_go_batches() {
    let draft = populated_draft();
    let script = draft.create_sql().unwrap();
    assert!(script.lines().any(|line| line.trim() == "GO"));
    let sql = execution_sql(&script);
    assert!(
        !sql.lines()
            .any(|line| line.trim().eq_ignore_ascii_case("GO"))
    );
    assert!(sql.contains("USE [msdb]"));
    assert!(sql.contains("msdb.dbo.sp_add_job"));
    assert!(sql.contains("EndSave:"));
    assert!(sql.contains("N'nightly''s job'"));
}

#[test]
fn agent_job_alerts_query_and_parser_escape_and_describe() {
    let sql = mssql_agent_job_alerts_sql("night's job");
    assert!(sql.contains("msdb.dbo.sysalerts"));
    assert!(sql.contains("j.job_id = a.job_id"));
    assert!(!sql.contains("sysnotifications"));
    assert!(!sql.contains("n.job_id"));
    assert!(sql.contains("j.name = N'night''s job'"));
    assert!(sql.contains("ORDER BY a.name"));

    let result = QueryResult {
        columns: Vec::new(),
        rows: vec![
            vec![
                DbValue::Text("Severity 17".into()),
                DbValue::Integer(17),
                DbValue::Integer(50001),
            ],
            vec![
                DbValue::Text(String::new()),
                DbValue::Integer(0),
                DbValue::Integer(0),
            ],
            vec![
                DbValue::Text("Disk full".into()),
                DbValue::Text("19".into()),
                DbValue::Real(900.0),
            ],
        ],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    };
    let alerts = parse_agent_job_alerts(&result);
    assert_eq!(alerts.len(), 2);
    assert_eq!(alerts[0].name, "Severity 17");
    assert_eq!(alerts[0].severity, 17);
    assert_eq!(alerts[0].message_id, 50001);
    assert!(alerts[0].summary().contains("严重性 17"));
    assert!(alerts[0].summary().contains("消息 50001"));
    assert_eq!(alerts[1].name, "Disk full");
    assert_eq!(alerts[1].severity, 19);
    assert_eq!(alerts[1].message_id, 900);
}

#[test]
fn agent_job_labels_cover_ssms_values() {
    assert_eq!(step_action_label(1), "退出作业并报告成功");
    assert_eq!(step_action_label(4), "转到步骤");
    assert!(step_action_label(99).contains("99"));
    assert_eq!(subsystem_label("tsql"), "Transact-SQL (T-SQL)");
    assert_eq!(subsystem_label("PowerShell"), "PowerShell");
    assert_eq!(schedule_freq_label(128), "CPU 空闲时");
    assert_eq!(month_relative_target_label(9), "工作日");
    assert_eq!(month_relative_target_label(7), "周六");
    assert_eq!(month_relative_target_label(64), "值 64");
    assert_eq!(
        execution_sql("SELECT 1\nGO\nSELECT 2\n"),
        "SELECT 1\nSELECT 2\n"
    );
}

#[test]
fn agent_job_logs_query_and_parser_format_entries() {
    let all_sql = mssql_agent_job_logs_sql(None);
    assert!(all_sql.contains("SELECT TOP (200)"));
    assert!(all_sql.contains("msdb.dbo.sysjobhistory"));
    assert!(all_sql.contains("ORDER BY h.run_date DESC, h.run_time DESC, h.step_id DESC"));
    assert!(!all_sql.contains("WHERE j.name"));

    let job_sql = mssql_agent_job_logs_sql(Some("night's job"));
    assert!(job_sql.contains("WHERE j.name = N'night''s job'"));

    assert!(
        all_sql.contains("ISNULL(h.run_duration, 0)"),
        "job log SQL must select run_duration: {all_sql}"
    );
    let result = QueryResult {
        columns: Vec::new(),
        rows: vec![
            vec![
                DbValue::Text("nightly".into()),
                DbValue::Text("20261221".into()),
                DbValue::Integer(230000),
                DbValue::Integer(130),
                DbValue::Integer(0),
                DbValue::Text("(作业结果)".into()),
                DbValue::Integer(1),
                DbValue::Text("完成".into()),
            ],
            vec![
                DbValue::Text("nightly".into()),
                DbValue::Text("20261221".into()),
                DbValue::Integer(20000),
                DbValue::Integer(10000),
                DbValue::Integer(1),
                DbValue::Text("步骤 1".into()),
                DbValue::Integer(0),
                DbValue::Text("磁盘已满".into()),
            ],
            vec![
                DbValue::Text(String::new()),
                DbValue::Text("20261220".into()),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Integer(0),
                DbValue::Text(String::new()),
                DbValue::Integer(4),
                DbValue::Text(String::new()),
            ],
        ],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    };
    let entries = parse_agent_job_logs(&result);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].job_name, "nightly");
    assert_eq!(entries[0].time_label(), "2026-12-21 23:00:00");
    assert_eq!(entries[0].duration_label(), "00:01:30");
    assert_eq!(entries[0].step_label(), "0 · (作业结果)");
    assert_eq!(entries[0].status_label(), "成功");
    assert_eq!(entries[0].message, "完成");
    assert_eq!(entries[1].time_label(), "2026-12-21 02:00:00");
    assert_eq!(entries[1].duration_label(), "01:00:00");
    assert_eq!(entries[1].step_label(), "1 · 步骤 1");
    assert_eq!(entries[1].status_label(), "失败");
    assert_eq!(entries[1].message, "磁盘已满");
    assert_eq!(format_run_duration(0), "00:00:00");
    assert_eq!(format_run_duration(-5), "00:00:00");
    assert_eq!(format_run_duration(230001), "23:00:01");
    assert_eq!(format_run_duration(10_000_000), "1000:00:00");
}

#[test]
fn agent_job_filter_options_query_parse_and_resolve() {
    let sql = mssql_agent_job_names_sql();
    assert!(sql.contains("msdb.dbo.sysjobs"));
    assert!(sql.contains("ORDER BY j.name"));

    let result = QueryResult {
        columns: Vec::new(),
        rows: vec![
            vec![DbValue::Text("backup".into())],
            vec![DbValue::Text("  ".into())],
            vec![DbValue::Text("DB nightly".into())],
        ],
        affected_rows: None,
        elapsed: Duration::ZERO,
        truncated: false,
    };
    let jobs = parse_agent_job_names(&result);
    assert_eq!(jobs, vec!["backup", "DB nightly"]);

    assert_eq!(filter_job_names(&jobs, ""), vec!["backup", "DB nightly"]);
    assert_eq!(filter_job_names(&jobs, "  NIGHT "), vec!["DB nightly"]);
    assert_eq!(filter_job_names(&jobs, "cleanup"), Vec::<&str>::new());
    assert_eq!(
        resolve_job_query(&jobs, "db nightly").as_deref(),
        Some("DB nightly")
    );
    assert_eq!(
        resolve_job_query(&jobs, "night").as_deref(),
        Some("DB nightly")
    );
    assert_eq!(resolve_job_query(&jobs, "nope"), None);
    assert_eq!(resolve_job_query(&jobs, "  "), None);

    let mut state = AgentLogDialogState::new(1, Some("  DB nightly  ".into()));
    assert_eq!(state.job.as_deref(), Some("DB nightly"));
    assert_eq!(state.job_query, "DB nightly");
    state.jobs = jobs.clone();
    state.set_job_filter(Some("backup".into()));
    assert_eq!(state.job.as_deref(), Some("backup"));
    assert_eq!(state.job_query, "backup");
    state.set_job_filter(None);
    assert_eq!(state.job, None);
    assert_eq!(state.job_query, "");
    state.set_job_filter(Some("new job".into()));
    assert_eq!(state.job.as_deref(), Some("new job"));
    assert_eq!(state.job_query, "new job");
    assert!(state.jobs.iter().any(|job| job == "new job"));
}
